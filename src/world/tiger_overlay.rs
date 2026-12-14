use crate::resistance_feed::{ResistanceFeed, TigerAssignment, TigerCharge};

/// Diagnostic view of the local caster's single persistent Tiger Strike overlay.
#[derive(Default)]
pub(super) struct TigerOverlayObserver {
    held: Option<(TigerAssignment, u16)>,
}

fn overlay(feed: &ResistanceFeed, assignment: &TigerAssignment) -> Option<u16> {
    // states.txt progressive_damage and overlay.txt progressive_damage_1/2/3.
    match feed.tiger_charge(assignment) {
        TigerCharge::Tier(1) => Some(230),
        TigerCharge::Tier(2) => Some(231),
        TigerCharge::Tier(3) => Some(232),
        _ => None,
    }
}

impl TigerOverlayObserver {
    pub(super) fn configured() -> Option<Self> {
        (std::env::var("D2R_TRACE_TIGER_OVERLAY").as_deref() == Ok("1")).then(Self::default)
    }

    /// Sample synchronously after an ordered update. A held ticket is valid
    /// only while the current feed confirms both its assignment and tier.
    pub(super) fn observe(&mut self, feed: &ResistanceFeed) -> Option<(Option<u16>, Option<u16>)> {
        if let Some((ticket, id)) = &self.held
            && overlay(feed, ticket) == Some(*id)
        {
            return None;
        }
        let previous = self.held.take().map(|(_, id)| id);
        self.held = feed.tiger_assignment().and_then(|ticket| {
            let id = overlay(feed, &ticket)?;
            Some((ticket, id))
        });
        let current = self.held.as_ref().map(|(_, id)| *id);
        (previous.is_some() || current.is_some()).then_some((previous, current))
    }
}
