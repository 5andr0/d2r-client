//! The first foliage composite and capture share the live scene checks.
use super::admission::{Admission, Foreground, World, MAX_WAIT};
use std::time::Instant;

/// Per selection, independent of trace logging and the worker's admission timer.
#[derive(Default)]
pub(super) struct Reveal {
    waiting: Option<Instant>,
    replacement_seen: bool,
    shown: bool,
}

impl Reveal {
    // Only a successful same-selection replacement spawn earns a worker
    // window. Never restart a failed or already expired wait.
    pub fn replacement_started(&mut self, now: Instant) {
        if self.shown || self.replacement_seen {
            return;
        }
        self.replacement_seen = true;
        if self.waiting.is_none_or(|start| now.saturating_duration_since(start) < MAX_WAIT) {
            self.waiting = Some(now);
        }
    }

    // Evaluate after offscreen rendering so ambient preparation and draw receipts
    // can advance. Do not blank an already presented selection during later work.
    pub fn hold<J>(
        &mut self,
        now: Instant,
        selected: Option<u8>,
        foreground: &Foreground<J>,
        live: Option<Live<'_>>,
        refused: [bool; 2],
        encoded: bool,
    ) -> Option<String> {
        let scene = live?;
        if self.shown || selected.is_none() || scene.required.foliage == 0 {
            return None;
        }
        match ready(selected, foreground, Some(scene), refused) {
            Ok(true) => {
                self.shown = encoded;
                None
            }
            Err(error) => Some(error),
            Ok(false) => {
                // Budget deferrals and repeated polls never extend either phase.
                let start = *self.waiting.get_or_insert(now);
                if now.saturating_duration_since(start) >= MAX_WAIT {
                    Some(format!("Act {} scenery unavailable: incomplete scene", scene.act))
                } else {
                    Some("Loading character-select scene...".into())
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Requirements {
    pub shadows: bool,
    pub cutouts: bool,
    pub foliage: usize,
}

/// Travels with the actual particle owner across retention and live replacement.
pub(super) struct Ambient {
    required: bool,
    drawn: bool,
    failure: Option<String>,
}

impl Ambient {
    pub fn new(required: bool) -> Self {
        Self {
            required,
            drawn: false,
            failure: None,
        }
    }

    pub fn fail(&mut self, error: String) {
        self.failure.get_or_insert(error);
    }

    /// Called only after a successful encode. Return true for the first draw log.
    pub fn record_draw(&mut self, nonempty: bool) -> bool {
        let first = nonempty && !self.drawn;
        self.drawn |= nonempty;
        first
    }
}

#[derive(Clone, Copy)]
pub(super) struct Live<'a> {
    pub act: u8,
    pub admission: Admission,
    pub required: Requirements,
    pub shadows: bool,
    pub cutouts: bool,
    pub foliage: usize,
    pub ambient: &'a Ambient,
}

impl Live<'_> {
    // Only a new visit may discard a failed owner. A pending scene can
    // still recover in place, including after the loading notice expires.
    pub fn retry_on_reselect(self, visited: bool, refused: [bool; 2]) -> bool {
        visited && self.required.foliage != 0
            && ready(Some(self.act), &Foreground::<()>::Idle, Some(self), refused).is_err()
    }

    // A replacement inherits the old ambient owner. Check its own bindings before
    // the swap so a missing colour window cannot displace the visible scene.
    pub fn replaces(self, selected: Option<u8>, old: Live<'_>) -> bool {
        self.required == old.required
            && self
                .admission
                .replaces(selected, old.act, self.act, self.shadows)
            && self.check_bindings().is_ok()
    }

    fn check_bindings(self) -> Result<(), String> {
        let act = self.act;
        if (self.required.shadows || matches!(self.admission, Admission::Ready)) && !self.shadows {
            return Err(format!("Act {act} missing scene shadows"));
        }
        if self.required.cutouts && !self.cutouts {
            return Err(format!("Act {act} missing cutout bindings"));
        }
        if self.foliage < self.required.foliage {
            return Err(format!(
                "Act {act} incomplete foliage: {}/{}",
                self.foliage, self.required.foliage
            ));
        }
        Ok(())
    }
}

pub(super) fn ready<J>(
    selected: Option<u8>,
    foreground: &Foreground<J>,
    live: Option<Live<'_>>,
    refused: [bool; 2],
) -> Result<bool, String> {
    let Some(act) = selected else { return Ok(true) };
    if let Foreground::Failed(error) = foreground {
        return Err(format!("Act {act} scene loader: {error}"));
    }
    let Some(scene) = live.filter(|scene| scene.act == act) else {
        return Ok(false);
    };
    if let Some(error) = &scene.ambient.failure {
        return Err(format!("Act {act} ambient: {error}"));
    }
    // A replacement may already have admitted an earlier snapshot of the
    // world. Only its actual result can settle this selection.
    if matches!(foreground, Foreground::Loading(_)) {
        return Ok(false);
    }
    match scene.admission {
        Admission::Refused => return Err(format!("Act {act} foliage admission refused")),
        Admission::TimedOut(needs, last) => {
            // After timeout the feed has closed. A later refusal can prevent
            // replacement from ever starting, even while the old scene draws.
            if needs.refused(World { refused, ..last }) {
                return Err(format!(
                    "Act {act} required foliage refused after admission timeout"
                ));
            }
            return Ok(false);
        }
        Admission::Disabled | Admission::FoliageReady | Admission::Ready => {}
    }
    scene.check_bindings()?;
    Ok(!scene.ambient.required || scene.ambient.drawn)
}
