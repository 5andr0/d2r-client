//! Receipt-time actor custody for ordinary overhead chat.

use d2_gs::d2gs::WorldEvent;

use crate::wire::unit_overlay_visual::{OverlayRecipient, overhead_recipient as overlay_recipient}; // + objects
use crate::world::ClientWorld;

use super::{MessageLog, Overhead};

/// A single ordered change in the log reducer. `Show` refers to its just-appended row.
pub(super) enum OverheadChange {
    Show,
    Retire(u8, u32),
    Reset,
}

/// One state per connected game. Each admitted text belongs to its exact receive-time actor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OverheadReceipts {
    rows: Vec<(OverlayRecipient, Overhead)>,
}

impl OverheadReceipts {
    /// Once per ordered world event, after the world, movement tracker and log have applied it.
    /// True if the published rows changed. The resolver reads current confirmed peer generations.
    pub fn after_world(
        &mut self,
        event: &WorldEvent,
        log: &mut MessageLog,
        world: &ClientWorld,
        now_ms: u64,
        other_generation: impl Fn(u32) -> Option<u32>,
    ) -> bool {
        let change = log.overhead_change.take();
        if matches!(event, WorldEvent::ActLoaded { .. } | WorldEvent::UnloadComplete)
            || matches!(change, Some(OverheadChange::Reset))
        {
            let changed = !self.rows.is_empty();
            self.rows.clear();
            return changed;
        }

        let previous_len = self.rows.len();
        self.rows.retain(|(owner, row)| {
            now_ms < row.until_ms
                && overlay_recipient((row.unit_type, row.unit_id), world, &other_generation) == Some(*owner)
        });
        let mut changed = self.rows.len() != previous_len;

        match change {
            Some(OverheadChange::Show) => {
                let row = log.overhead.last().expect("overhead show appended a row");
                let unit = (row.unit_type, row.unit_id);
                changed |= self.retire(unit);
                if let Some(owner) = overlay_recipient(unit, world, &other_generation) {
                    self.rows.push((owner, row.clone()));
                    changed = true;
                }
            }
            Some(OverheadChange::Retire(kind, id)) => changed |= self.retire((kind, id)),
            _ => {}
        }
        changed
    }

    fn retire(&mut self, unit: (u8, u32)) -> bool {
        let previous_len = self.rows.len();
        self.rows.retain(|(_, row)| (row.unit_type, row.unit_id) != unit);
        self.rows.len() != previous_len
    }

    /// The caller supplies the identity of the actor in the resident frame and the current session clock.
    /// Re-evaluate the deadline on redraws, including when there have been no more world events.
    pub fn visible_for(&self, actor: OverlayRecipient, now_ms: u64) -> Option<&Overhead> {
        self.rows.iter().find_map(|(owner, row)| {
            (*owner == actor && row.at_ms <= now_ms && now_ms < row.until_ms).then_some(row)
        })
    }
}
