//! Local cast audio on the connected Play thread. The owner reducer admits each Whirlwind.

use super::owner_whirlwind::{Attempt, Fact, Receipt};
use crate::cast_sounds::{self, CastSounds};
use crate::item_sounds::ItemSounds;

const WHIRLWIND: u16 = 151;

/// Used by both existing cast-start sound call sites after a successful write.
pub(super) fn play_sent(
    sounds: &mut ItemSounds,
    class: Option<u8>,
    skill: u16,
    delay: Option<cast_sounds::StartDelay>,
    anim_ctx: Option<cast_sounds::HeroAnimContext>,
) {
    if skill != WHIRLWIND {
        cast_sounds::play(sounds, class, u32::from(skill), delay, anim_ctx);
    }
}

/// `barbarian_whirlwind_hd.flac` is a 3.286 s non-looping clip (`Loop 0`, `Fade Out 6`); when the server's
/// Whirlwind state (174) remains active across a long spin, restart cleanly before silence.
const WHIRLWIND_RETRIGGER_MS: u64 = 2_900;

/// One per Network, following its reducer's single ordered stream across placements, backed by the confirmed
/// server Whirlwind state (`174`) so rapid-click ambiguity or multi-second spins never mute or hang audio.
#[derive(Default)]
pub(super) struct WhirlwindSound {
    last_admitted_write: Option<u64>,
    /// State 174 can replace the clip (or retry a refused start) within the same admitted spin.
    owner: Option<Attempt>,
    voice: Option<(u64, u64)>,
    /// The owner reducer ended the admitted spin (`StoppedFollowing` / `StateRemoved` / `Retired`) while the
    /// server's state 174 may still be on for a few milliseconds. Until that state goes off or a new spin is admitted,
    /// the state reconcile does not start a fresh voice.
    ended_by_owner: bool,
}

/// The owner can stop just before the server clears state 174. Suppress a restart during
/// that gap to avoid a fresh attack and a 6-tick (240 ms) fade at the end of the spin.
fn state_wants_start(voice_started_ms: Option<u64>, ended_by_owner: bool, now_ms: u64) -> bool {
    match voice_started_ms {
        None => !ended_by_owner,
        Some(started_ms) => now_ms.saturating_sub(started_ms) >= WHIRLWIND_RETRIGGER_MS,
    }
}

pub(super) trait SpinAudio {
    fn start_spin(&mut self) -> Option<u64>;
    fn stop_spin(&mut self, voice: u64);
}

impl SpinAudio for ItemSounds {
    fn start_spin(&mut self) -> Option<u64> {
        if !cast_sounds::on() {
            return None;
        }
        let row = CastSounds::installed()
            .and_then(|table| table.row(u32::from(WHIRLWIND)))
            .and_then(|row| row.stsound.as_deref())?;
        self.play_resolved_voice(row)
    }

    fn stop_spin(&mut self, voice: u64) {
        self.stop_voice(voice);
    }
}

impl WhirlwindSound {
    pub(super) fn observe(&mut self, receipt: Receipt, now_ms: u64, sounds: &mut impl SpinAudio) {
        #[cfg(all(test, windows, any(feature = "world", feature = "private-whirlwind-owner-fixture")))]
        super::whirlwind_grouped::record(receipt);
        let attempt = receipt.attempt;
        match receipt.fact {
            Fact::Admitted => {
                if self.last_admitted_write.is_some_and(|last| attempt.written_at <= last) {
                    return;
                }
                self.last_admitted_write = Some(attempt.written_at);
                self.owner = Some(attempt);
                self.ended_by_owner = false;
                self.restart_voice(now_ms, sounds);
            }
            Fact::StoppedFollowing | Fact::StateRemoved | Fact::Retired => {
                if self.owner == Some(attempt) {
                    self.owner = None;
                    self.stop_voice(sounds);
                    self.ended_by_owner = whirlwind_end_latch();
                }
            }
            Fact::ConfirmedPoint { .. } | Fact::TerminalObservation(_) => {}
        }
    }

    /// Reconcile against confirmed server Whirlwind state `174` (`states.txt` `whirlwind`).
    /// Starts cleanly if state `174` is active without a live voice (e.g. after owner ambiguity from a rapid
    /// click or when a continuous spin exceeds the 3.286 s `barbarian_whirlwind_hd` clip), and stops immediately
    /// when state `174` turns off or the hero dies/leaves.
    pub(super) fn observe_state(&mut self, spinning: bool, now_ms: u64, sounds: &mut impl SpinAudio) {
        if !spinning {
            self.owner = None;
            self.stop_voice(sounds);
            self.ended_by_owner = false;
            return;
        }
        if state_wants_start(self.voice.map(|(_, started_ms)| started_ms), self.ended_by_owner, now_ms) {
            self.restart_voice(now_ms, sounds);
        }
    }

    /// Stop any active Whirlwind voice on a confirmed server end (such as `0xA5 QueueSkillStop` for
    /// skill 151 or hero death) even when the voice was started from state 174 without an admitted owner.
    /// Latches against a stray restart while state 174 lingers briefly before `0xA9`.
    pub(super) fn observe_confirmed_stop(&mut self, sounds: &mut impl SpinAudio) {
        self.owner = None;
        let had_voice = self.voice.is_some();
        self.stop_voice(sounds);
        if had_voice {
            self.ended_by_owner = whirlwind_end_latch();
        }
    }

    fn restart_voice(&mut self, now_ms: u64, sounds: &mut impl SpinAudio) {
        self.stop_voice(sounds);
        self.voice = sounds.start_spin().map(|id| (id, now_ms));
    }

    fn stop_voice(&mut self, sounds: &mut impl SpinAudio) {
        if let Some((id, _)) = self.voice.take() {
            sounds.stop_spin(id);
        }
    }
}

/// Off switch for the end latch (`D2R_WHIRLWIND_END_LATCH=0` restores the reconcile restart).
fn whirlwind_end_latch() -> bool {
    std::env::var("D2R_WHIRLWIND_END_LATCH").map_or(true, |v| v != "0")
}

#[cfg(test)]
mod retirement;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whirlwind_owner_end_is_not_restarted_by_the_lingering_state() {
        // No voice, the owner ended the spin, state 174 still on for 1 ms: no restart.
        assert!(!state_wants_start(None, true, 29_749));
        // No voice and no owner end (rapid-click ambiguity, a spin first seen by state): start.
        assert!(state_wants_start(None, false, 29_749));
        // A live voice restarts only past the retrigger, owner end or not.
        assert!(!state_wants_start(Some(29_267), false, 29_749));
        assert!(state_wants_start(Some(1_000), false, 1_000 + WHIRLWIND_RETRIGGER_MS));
    }
}
