//! Per-user preview gains, in their own file beside the global options.

use super::{AUDIO, Audio, State};
use d2r_ui::options::store::{Backend, file::FileBackend};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;

const DOC: &str = "bestiary-audio.json";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
struct Volumes {
    effects_pct: u8,
    ambience_pct: u8,
}

impl Default for Volumes {
    fn default() -> Self {
        Self::new(100, 35)
    }
}

impl Volumes {
    fn new(effects_pct: u8, ambience_pct: u8) -> Self {
        Self { effects_pct: effects_pct.min(100), ambience_pct: ambience_pct.min(100) }
    }

    fn load(backend: &dyn Backend) -> Result<Self, String> {
        let Some(text) = backend.read(DOC)? else { return Ok(Self::default()) };
        let stored: Self = serde_json::from_str(&text).map_err(|err| format!("{DOC}: {err}"))?;
        Ok(Self::new(stored.effects_pct, stored.ambience_pct))
    }

    fn save(self, backend: &mut dyn Backend) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self).map_err(|err| err.to_string())?;
        backend.write(DOC, &(text + "\n"))
    }
}

struct Preferences {
    backend: FileBackend,
    volumes: Volumes,
}

impl Preferences {
    fn load(backend: FileBackend) -> Self {
        let volumes = Volumes::load(&backend).unwrap_or_else(|err| {
            eprintln!("906 Bestiary audio settings: {err}");
            Volumes::default()
        });
        Self { backend, volumes }
    }
}

thread_local! {
    static PREFS: RefCell<Preferences> = RefCell::new(Preferences::load(FileBackend::user()));
}

pub fn bestiary_volumes() -> (u8, u8) {
    PREFS.with_borrow(|prefs| (prefs.volumes.effects_pct, prefs.volumes.ambience_pct))
}

pub fn set_bestiary_volumes(effects_pct: u8, ambience_pct: u8) {
    let volumes = Volumes::new(effects_pct, ambience_pct);
    let changed = PREFS.with_borrow_mut(|prefs| {
        if prefs.volumes == volumes {
            return false;
        }
        prefs.volumes = volumes;
        true
    });
    if !changed {
        return;
    }
    AUDIO.with_borrow(|state| {
        if let State::On(audio) = state {
            apply(audio, (volumes.effects_pct, volumes.ambience_pct));
        }
    });
    // Persist after publishing the live gain, outside the mixer lock.
    PREFS.with_borrow_mut(|prefs| {
        if let Err(err) = volumes.save(&mut prefs.backend) {
            eprintln!("906 Bestiary audio settings: {err}");
        }
    });
}

pub(super) fn apply(audio: &Audio, (effects, ambience): (u8, u8)) {
    if let Ok(mut mixer) = audio.mixer.lock() {
        mixer.set_bestiary_volumes(effects, ambience);
        let sample = mixer.clock;
        drop(mixer);
        println!("906 Bestiary audio volumes effects={effects} ambience={ambience} sample={sample}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{BestiarySkillSound, Category, Kind, SELECTOR_SEED, Selector,
        bestiary_audition, bestiary_skill_frame, bestiary_skill_sound, category_volume,
        cinematic_scene, overlay_audio};
    use d2r_audio::mix::{TapBlock, CAPTURE_RATE};
    use d2r_ui::options::store;
    use std::sync::{Arc, mpsc::Receiver};

    #[test]
    fn bestiary_volume_settings_are_local_and_round_trip() {
        let dir = std::env::temp_dir().join(format!("d2r-bestiary-volume-{}", std::process::id()));
        let mut backend = FileBackend::new(&dir);
        let global = r#"{"version":2,"options":{"audio.sound":68}}"#;
        backend.write(store::DOC, global).unwrap();
        assert_eq!(Volumes::load(&backend).unwrap(), Volumes::new(100, 35));
        assert!(backend.read(DOC).unwrap().is_none());
        backend.write(DOC, r#"{"ambience_pct":240}"#).unwrap();
        assert_eq!(Volumes::load(&backend).unwrap(), Volumes::new(100, 100));
        Volumes::new(0, 69).save(&mut backend).unwrap();
        assert_eq!(Volumes::load(&FileBackend::new(&dir)).unwrap(), Volumes::new(0, 69));
        assert_eq!(backend.read(store::DOC).unwrap().as_deref(), Some(global));
        std::fs::remove_file(backend.path(DOC)).unwrap();
        std::fs::remove_file(backend.path(store::DOC)).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    fn with_audio<R>(f: impl FnOnce(&mut Audio) -> R) -> R {
        AUDIO.with_borrow_mut(|state| match state {
            State::On(audio) => f(audio),
            _ => panic!("expected installed mixer"),
        })
    }

    const STEP: f64 = 0.1;

    fn mixer_block(tap: &Receiver<Arc<TapBlock>>) -> Vec<f32> {
        with_audio(|audio| audio.pump(None, STEP, None));
        let samples: Vec<_> = tap.try_iter().flat_map(|block| block.samples.clone()).collect();
        assert_eq!(samples.len(), (STEP * CAPTURE_RATE as f64) as usize * 2);
        samples
    }

    fn restart_selector(audio: &mut Audio) {
        audio.sel = Selector::new(SELECTOR_SEED.0, SELECTOR_SEED.1);
    }

    fn current_global_options() -> (u8, u8, [u8; 8]) {
        use d2r_audio::music;
        (music::sound_volume(), music::music_volume(), Category::ALL.map(category_volume))
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().map(|sample| sample.abs()).fold(0.0, f32::max)
    }

    #[test]
    #[ignore = "uses installed Act II and monster audio, with D2R_BESTIARY_VOLUME_PROOF output folder"]
    fn bestiary_scope_volumes_installed_pcm() {
        let _ = d2r_assets::gamefiles::require();
        let out = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_VOLUME_PROOF").unwrap());
        let proof_settings = out.join(format!("settings-{}", std::process::id()));
        PREFS.with_borrow_mut(|prefs| *prefs = Preferences::load(FileBackend::new(&proof_settings)));
        let wav = out.join("installed-mixer.wav");
        let audio = Audio::open(Kind::Capture(wav.to_string_lossy().into_owned())).unwrap();
        AUDIO.with_borrow_mut(|state| *state = State::On(Box::new(audio)));
        let tap = with_audio(|audio| {
            audio.gains();
            let mut m = audio.mixer.lock().unwrap();
            m.bypass_compressors = true; // the matched reference compares linear bus gains
            m.set_class_gains(0.8, 0.6);
            m.tap(32)
        });
        mixer_block(&tap);
        let options = current_global_options();
        assert_eq!(bestiary_volumes(), (100, 35));
        let mut marks = Vec::new();
        let mut gameplay = |label: &str| {
            with_audio(|audio| {
                restart_selector(audio);
                audio.play("Bestiary volume proof gameplay", "fallen_attack_1").unwrap();
            });
            let sample = with_audio(|audio| audio.mixer.lock().unwrap().clock);
            let samples = mixer_block(&tap);
            assert!(peak(&samples) > 1e-4);
            marks.push(serde_json::json!({"label": label, "sample": sample, "peak": peak(&samples)}));
            samples
        };
        let game_before = gameplay("gameplay_before");
        // The reference passes keep the original voices and sample clocks identical
        // while isolating each scope. The last pass changes gains during playback.
        let schedule = [(100, 35), (0, 35), (50, 35), (100, 35), (100, 0), (100, 50), (100, 100)];
        let mut capture_pass = |case: &str, settings: [(u8, u8); 7]| {
            set_bestiary_volumes(settings[0].0, settings[0].1);
            overlay_audio(true, true, 1);
            cinematic_scene(Some(2));
            bestiary_skill_frame(Some(123));
            bestiary_skill_sound(123, BestiarySkillSound::StartTravel {
                token: 1, name: "sorceress_inferno".into(), world: [0.0; 3],
            });
            bestiary_audition("fallen_attack_1");
            let travel = with_audio(|audio| {
                restart_selector(audio);
                audio.sync_cinematic_audio(super::super::cinematic::requested_act(true));
                audio.bestiary_skill_tick();
                audio.bestiary_tick(STEP, None);
                audio.cinematic_audio_tick(STEP);
                audio.preview.skill.travel[&1].voice.unwrap()
            });
            let samples = settings.map(|(effects, ambience)| {
                set_bestiary_volumes(effects, ambience);
                let sample = with_audio(|audio| audio.mixer.lock().unwrap().clock);
                mixer_block(&tap); // one block for the ramp
                let stable = mixer_block(&tap);
                with_audio(|audio| assert!(audio.mixer.lock().unwrap().playing(travel)));
                marks.push(serde_json::json!({"label":case,"effects":effects,"ambience":ambience,
                    "sample":sample,"measure_sample":sample + (STEP * CAPTURE_RATE as f64) as u64,"peak":peak(&stable)}));
                stable
            });
            overlay_audio(false, false, 1);
            assert_eq!(peak(&mixer_block(&tap)), 0.0);
            samples
        };
        let effects_only = capture_pass("effects_reference", [(100, 0); 7]);
        let ambience_only = capture_pass("ambience_reference", [(0, 100); 7]);
        let both = capture_pass("live_changes", schedule);
        for (i, (effects, ambience)) in schedule.into_iter().enumerate() {
            assert!(peak(&effects_only[i]) > 1e-4 && peak(&ambience_only[i]) > 1e-4, "empty reference {i}");
            assert!(peak(&both[i]) < 0.99, "clipped reference {i}");
            for ((actual, effects_src), ambience_src) in both[i].iter().zip(&effects_only[i]).zip(&ambience_only[i]) {
                let expected = effects_src * f32::from(effects) / 100.0 + ambience_src * f32::from(ambience) / 100.0;
                assert!((actual - expected).abs() < 2e-6, "phase {i}, got {actual}, expected {expected}");
            }
        }
        set_bestiary_volumes(0, 35);
        overlay_audio(true, true, 2);
        assert_eq!(bestiary_volumes(), (0, 35));
        assert_eq!(Volumes::load(&FileBackend::new(&proof_settings)).unwrap(), Volumes::new(0, 35));
        overlay_audio(false, false, 2);
        // Both saved sliders can be at zero while ordinary gameplay still uses the
        // exact pre-Bestiary mix and global Audio options.
        set_bestiary_volumes(0, 0);
        with_audio(|audio| {
            restart_selector(audio);
            audio.play("Bestiary volume proof gameplay after exit", "fallen_attack_1").unwrap();
        });
        let sample = with_audio(|audio| audio.mixer.lock().unwrap().clock);
        let game_after = mixer_block(&tap);
        assert_eq!(game_before, game_after);
        assert_eq!(current_global_options(), options);
        marks.push(serde_json::json!({"label":"gameplay_after_zero_bestiary","sample":sample,"peak":peak(&game_after)}));
        super::super::shutdown();
        std::fs::write(out.join("installed-mixer.json"), serde_json::to_vec_pretty(&marks).unwrap()).unwrap();
    }
}
