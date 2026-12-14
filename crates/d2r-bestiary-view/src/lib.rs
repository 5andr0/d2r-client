//! cinema: the Bestiary render view of the world client.
//!
//! The view itself is the d2r-es viewer's (`bestiary_view` and the modules it names). Its sources are copies of
//! the viewer's, taken unchanged at the repository split except for the depth of `include_str!` paths in test code;
//! port viewer changes here explicitly. This crate root
//! stands in for the viewer's binary root: it re-exports the modules the viewer moved into the engine
//! (`d2r_render::world_host`) under the same names and gives small client shims for the viewer-only seams
//! (`ui::BestiaryUi`, `scene` stage inputs, the NR and audio modules, which stay off in the client).
//!
//! Shared resources: the view draws with the client's world scene (`WorldFrameHost::bestiary_scene`): its
//! device and queue, environment, Standard pipeline, bound windows, lights, display chain and casters. Its own unit
//! loads (one monster at a time) and offscreen targets are the viewer's.
//!
//! Off switches: `D2R_CLIENT_BESTIARY3D=0` (the client never calls the view), and the viewer's own
//! `D2R_BESTIARY_VIEW=0` (the page says the view is not drawn).
//!
//! Sound (`map-audio`, the client's world build): the copy of the viewer's `audio`, hosted on the client's mixer.
//!
//! Left out (viewer-only, off in the client): DLSS NR of the preview (`dlss-nr`), the headless cinematic capture.
//!
//! Tests: the lib test target builds the sound only (`audio` with its shims, `--features
//! map-audio`), so its tests run in the client (the VPS `t-bestiary` step). The render view's copied
//! `#[cfg(test)]` modules need the viewer's binary root (`crate::monsters`) and its `naga` dev dependency; their
//! originals run in d2r-es-viewer, so the test build leaves the view modules out (`#[cfg(not(test))]`).
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_code, clippy::all)]

pub use d2r_render::world_host::extent::ext;
pub use d2r_render::world_host::{gameplay_nr, generated, lava, rof, source, sr};
pub use source::Any;

#[cfg(not(test))]
pub mod nr;
#[cfg(not(test))]
pub mod stage;
#[cfg(not(test))]
pub mod scene;
#[cfg(not(test))]
pub mod ui;

#[cfg(not(test))]
pub mod bestiary_view;
#[cfg(not(test))]
pub mod bestiary_chaos;
#[cfg(not(test))]
pub mod bestiary_stage;
#[cfg(not(test))]
pub mod bestiary_shadow;
#[cfg(not(test))]
pub mod bestiary_orbit;
#[cfg(not(test))]
pub mod bestiary_stone;

/// The viewer's sound, copied (skill sounds, the preview unit's animation sounds, auditions, the shield block pool and the
/// cinematic ambience), unchanged. In the client it is hosted on the client's mixer (`audio::host`): it
/// opens no device and leaves the mixer's own options and the level music to the client.
#[cfg(feature = "map-audio")]
pub mod audio;

/// The viewer's hero class seam for the Sorceress shout row. The client's Bestiary casts no player skill, so no class
/// is current and the row is not a shout (the viewer's answer without a current class).
#[cfg(feature = "map-audio")]
pub(crate) mod classes {
    pub(crate) fn shout_vocal(_skill: u32, _sound: &str, _delay: i64) -> bool {
        false
    }
}

/// The viewer's recorder seam (record without the recorder: the viewer's own off build of it).
#[cfg(feature = "map-audio")]
pub(crate) mod record {
    pub fn audio_source(_rate: u32, _channels: u16) {}
    pub fn audio_wanted() -> Option<bool> {
        None
    }
    pub fn push_audio(_first_frame: u64, _pcm: &[f32]) {}
}

/// The viewer's frame-thread priority helper (its stage child run lowers itself); the client leaves priorities alone.
pub(crate) fn set_frame_priority(_p: i32) -> bool {
    false
}

/// The viewer's process clock (the engine's, shared with the client's watchdog and scene).
pub use d2r_render::world_limits::PROCESS_T0;

/// The viewer's heap counter. The viewer installs it as its global allocator; the client does not, so the stage
/// payload release log reads zero heap here.
pub(crate) struct HeapCount {
    pub live: std::sync::atomic::AtomicUsize,
    pub peak: std::sync::atomic::AtomicUsize,
}
pub(crate) static HEAP: HeapCount =
    HeapCount { live: std::sync::atomic::AtomicUsize::new(0), peak: std::sync::atomic::AtomicUsize::new(0) };

/// The viewer's Win32 thread priority call (stage residency workers); the client leaves priorities alone.
#[allow(non_snake_case)]
pub(crate) unsafe fn SetThreadPriority(_thread: *mut std::ffi::c_void, _priority: i32) -> i32 {
    0
}

/// The viewer's memory line for stage residency logs; the client has no sampler.
pub(crate) fn mem_line() -> String {
    String::new()
}

/// The test build's stand-in for the view module (left out of the test build): the preview unit id the
/// sound reads, the value of `bestiary_view::PREVIEW_ID`.
#[cfg(test)]
pub mod bestiary_view {
    pub const PREVIEW_ID: u64 = u64::MAX - 1260;
}

/// Whether the client hosts the view (`D2R_CLIENT_BESTIARY3D=0` off).
#[cfg(not(test))]
pub fn enabled() -> bool {
    std::env::var("D2R_CLIENT_BESTIARY3D").map_or(true, |v| v != "0") && bestiary_view::enabled()
}

/// One frame of the render view on `scene` (the viewer's main-loop call of `bestiary_view::frame`, with the
/// stage inputs of `scene::stage_inputs`). `focus`: the world rig's focus. Err: the scene has no live display
/// programs; the view is not drawn.
#[cfg(not(test))]
pub fn frame(
    ov: &mut d2r_ui::overlay::Overlay,
    view: &mut bestiary_view::BestiaryView,
    root: &std::path::Path,
    scene: &scene::Scene,
    focus: [f32; 3],
) -> Result<(), &'static str> {
    let stage = scene::stage_inputs(scene).ok_or("the scene has no display programs")?;
    let (env, sp, bm, bt, lights, display) = scene.bestiary_inputs();
    let mut u = ui::BestiaryUi { ov, bestiary_view: view };
    bestiary_view::frame(&mut u, root, (&scene.dev.device, &scene.dev.queue, env, sp, bm, bt, lights, display), scene.bestiary_caster(), stage, focus, false);
    Ok(())
}

/// The viewer's per-frame sound seams for the client's Bestiary page (viewer `BestiaryUi::sync_audio` and the scene's
/// sound tick), on the client's mixer (`audio::host`). The sound starts at the first Bestiary frame. From then
/// it runs as in the viewer with its menu open: paused, so its gameplay half (level ambience, monsters, casts, level
/// music) never runs and only the Bestiary half plays: the preview unit's animation sounds, the skill preview cues and
/// travel loops, the shield block pool, the Sounds dropdown auditions and the cinematic ambience. Off:
/// `D2R_CLIENT_BESTIARY_AUDIO=0`, or the viewer's `D2R_AUDIO=0`.
#[cfg(feature = "map-audio")]
#[derive(Default)]
pub struct Audio {
    started: bool,
    was_open: bool,
}

#[cfg(feature = "map-audio")]
impl Audio {
    pub fn enabled() -> bool {
        std::env::var("D2R_CLIENT_BESTIARY_AUDIO").map_or(true, |v| v != "0")
    }

    fn unpause_on() -> bool {
        std::env::var("D2R_CLIENT_BESTIARY_AUDIO_UNPAUSE").map_or(true, |v| v.trim() != "0")
    }

    /// Before the view's frame (the viewer ticks its sound in the world frame, before `frame` publishes the next
    /// preview clip and skill cues). `listener`: the world rig's focus (the viewer passes its player position).
    pub fn before_view(&mut self, ov: &mut d2r_ui::overlay::Overlay, listener: [f32; 3]) {
        use d2r_ui::overlay::Screen;
        let open = ov.screen == Screen::Bestiary;
        let unpause = Self::unpause_on();
        if !Self::enabled() || !(open || if unpause { self.was_open } else { self.started }) {
            return;
        }
        if !std::mem::replace(&mut self.started, true) {
            // viewer BestiaryUi::new: the page's Effects / Ambience rows show the stored Bestiary volumes
            let (effects_pct, ambience_pct) = audio::bestiary_volumes();
            ov.bestiary.set_preview_volumes(d2r_ui::bestiary::BestiaryVolumes { effects_pct, ambience_pct });
            println!("d2r-client bestiary audio: the viewer's Bestiary sound on the client mixer (Effects {effects_pct}, Ambience {ambience_pct})");
        }
        // Pause only while Bestiary is open so closing Bestiary cleanly
        // stops Cinematic View ambience, un-ducks town music, and restores connected gameplay cast/melee cues.
        let paused = if unpause { open } else { true };
        d2r_audio::music::set_paused(paused);
        audio::overlay_audio(paused, open, ov.bestiary_serial());
        if open {
            if let Some(v) = ov.bestiary.take_preview_volume_edit() {
                audio::set_bestiary_volumes(v.effects_pct, v.ambience_pct);
            }
            if let Some(name) = ov.bestiary.take_audition() {
                audio::bestiary_audition(&name);
            }
            audio::tick(listener, 0.0);
        } else if !unpause {
            audio::tick(listener, 0.0);
        }
        self.was_open = open;
    }
}
