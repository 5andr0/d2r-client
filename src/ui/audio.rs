//! The Audio page and the Viewer page sound rows on the client's one mixer (`item_sounds::open_output`,
//! clientui HOOK). The window calls [`apply`] every frame with the overlay's effective Sound and Music and the
//! options store; the mixer is touched only when a value changed. The menu does not pause the sounds: connected play
//! is not frozen.
//!
//! - **Sound / Music** (`audio.sound`, `audio.music`): the viewer's class gains (`d2r_audio::music::class_gains`:
//!   Sound is the master volume, Music is multiplied under it; the mixer ramps a change over its next block). The
//!   same values go to `music::set_sound_volume` / `set_music_volume` (cinema's movie sound and front-end
//!   jukebox read them; [`feed_music`] also runs at the client start, before the front end).
//! - **Advanced sliders** (`audio.advanced_*`, the Preset carousel picks the set): the selected preset's eight values
//!   as the channel multipliers of their channels (`d2r_audio::advanced::Category`, value / 100, the viewer's
//!   gains rule; a channel whose bus is built later takes the kept value).
//! - **Sound On** (`viewer.audio`): off mutes the mixer output (`Mixer::mute`, the viewer's live rule).
//! - **Sound Compressor** (`viewer.audio_compressor`): off bypasses the channel compressors (`Mixer::bypass_compressors`).
use std::sync::{Mutex, Weak};

use d2r_audio::advanced::Category;
use d2r_audio::mix::{Mixer, Shared};
use d2r_ui::options::store;

/// What the window wants this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub sound: u8,
    pub music: u8,
    /// the Advanced sliders of the selected preset (`store::audio::ADVANCED` order)
    pub advanced: [u8; 8],
    pub sound_on: bool,
    pub compressor: bool,
}

impl Wanted {
    /// The overlay's effective Sound and Music (0-100) and the store's other sound rows.
    pub fn of(sound: i32, music: i32, s: &store::Store) -> Self {
        Wanted {
            sound: sound.clamp(0, 100) as u8,
            music: music.clamp(0, 100) as u8,
            advanced: store::audio::active(s),
            sound_on: s.get_bool(store::viewer::ids::AUDIO),
            compressor: s.get_bool(store::viewer::ids::AUDIO_COMPRESSOR),
        }
    }
}

struct Seam {
    mixer: Option<Weak<Mutex<Mixer>>>,
    /// the values last written to the mixer
    applied: Option<Wanted>,
    /// the values the window last gave
    wanted: Option<Wanted>,
}

static SEAM: Mutex<Seam> = Mutex::new(Seam { mixer: None, applied: None, wanted: None });

/// The output's mixer for the recorder's audio tap ([`super::recorder`]), independent of the sliders' switch.
static RECORD_MIXER: Mutex<Option<Weak<Mutex<Mixer>>>> = Mutex::new(None);

/// The client's output mixer while it lives (the recorder taps it).
pub fn record_mixer() -> Option<Shared> {
    RECORD_MIXER.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(Weak::upgrade)
}

fn seam() -> std::sync::MutexGuard<'static, Seam> {
    SEAM.lock().unwrap_or_else(|e| e.into_inner())
}

/// The client opened its output (`item_sounds::open_output`): the rows apply to `mixer` from now on.
pub fn adopt_mixer(mixer: &Shared) {
    *RECORD_MIXER.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::sync::Arc::downgrade(mixer));
    if !super::switch_on(super::SOUND_ENV) {
        return;
    }
    let mut s = seam();
    s.mixer = Some(std::sync::Arc::downgrade(mixer));
    s.applied = None;
    write(&mut s);
}

/// This frame's values (module note).
pub fn apply(sound: i32, music: i32, store: &store::Shared) {
    if !super::switch_on(super::SOUND_ENV) {
        return;
    }
    let Ok(st) = store.read() else { return };
    let v = Wanted::of(sound, music, &st);
    drop(st);
    let mut s = seam();
    if s.wanted == Some(v) && s.applied == Some(v) {
        return;
    }
    if s.wanted.is_none_or(|w| (w.sound, w.music) != (v.sound, v.music)) {
        feed_music(v.sound, v.music);
    }
    s.wanted = Some(v);
    write(&mut s);
}

/// The Sound and Music sliders for cinema's movie sound and jukebox (`music` seam).
pub fn feed_music(sound: u8, music: u8) {
    d2r_audio::music::set_sound_volume(sound);
    d2r_audio::music::set_music_volume(music);
}

/// The slot of category `c` in [`Wanted::advanced`] (`store::audio::ADVANCED` order, by the slider's widget name;
/// it differs from `Category::index`).
pub fn slot(c: Category) -> Option<usize> {
    store::audio::ADVANCED.iter().position(|(w, _)| Category::of_widget(w) == Some(c))
}

fn trace() -> bool {
    std::env::var_os("D2R_CLIENT_UI_TRACE").is_some()
}

fn write(s: &mut Seam) {
    let (Some(v), Some(mixer)) = (s.wanted, s.mixer.as_ref().and_then(Weak::upgrade)) else { return };
    let before = s.applied;
    if before == Some(v) {
        return;
    }
    let mut m = mixer.lock().unwrap_or_else(|e| e.into_inner());
    if before.is_none_or(|b| (b.sound, b.music) != (v.sound, v.music)) {
        let (sound, music) = d2r_audio::music::class_gains(v.sound, v.music);
        m.set_class_gains(sound, music);
        if before.is_none() || trace() {
            eprintln!("d2r-client options: Sound {} Music {} on the client mixer (gains {sound:.2} / {music:.2})", v.sound, v.music);
        }
    }
    for c in Category::ALL {
        let Some(i) = slot(c) else { continue };
        let value = v.advanced[i];
        if before.is_some_and(|b| b.advanced[i] == value) {
            continue;
        }
        let built: Vec<&str> = c.channels().iter().copied().filter(|ch| m.set_channel_multiplier(ch, f32::from(value) / 100.0)).collect();
        if before.is_some() || value != 100 || trace() {
            eprintln!(
                "d2r-client options: Advanced {} {value} -> channels {} x {:.2} (buses built now: {})",
                c.name(),
                c.channels().join(", "),
                f32::from(value) / 100.0,
                if built.is_empty() { "none yet, applied when built".to_string() } else { built.join(", ") }
            );
        }
    }
    if before.is_none_or(|b| b.sound_on != v.sound_on) {
        m.mute = !v.sound_on;
        if before.is_some() || !v.sound_on {
            eprintln!("d2r-client options: Sound On {} (client mixer)", if v.sound_on { "on" } else { "off: muted" });
        }
    }
    if before.is_none_or(|b| b.compressor != v.compressor) {
        m.bypass_compressors = !v.compressor;
        if before.is_some() || !v.compressor {
            eprintln!("d2r-client options: Sound Compressor {} (client mixer)", if v.compressor { "on" } else { "off: bypassed" });
        }
    }
    s.applied = Some(v);
}

/// The values last written to the mixer (tests).
#[cfg(test)]
pub fn applied() -> Option<Wanted> {
    seam().applied
}
