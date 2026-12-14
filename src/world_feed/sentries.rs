//! Candidate discovery for the scene that was attached when Play reduced an ordinary shot.
use super::{UnitOverlayLease, WorldCommands, unit_overlay::OverlaySeat};
use crate::sentry_observer::{ArmedShot, Body};
use std::sync::{Arc, Mutex, Weak};

#[derive(Debug, Default)]
pub(super) struct SentryQueue {
    pending: Vec<(OverlaySeat, Body, Weak<ArmedShot>)>,
}

impl SentryQueue {
    pub(super) fn offer(&mut self, seat: OverlaySeat, action: &Arc<ArmedShot>) {
        // The observer is the only persistent strong owner. A replacement or removal
        // retires the old allocation even between two frames with the same actor snapshot.
        self.pending.retain(|(_, _, old)| old.strong_count() != 0);
        self.pending.push((seat, action.sentry.body, Arc::downgrade(action)));
    }

    pub(super) fn clear(&mut self) {
        self.pending.clear();
    }
}

/// Forward this exact request to Play with an independently observed drawn body.
/// The request does not transfer ownership of the action or select an animation.
pub(crate) struct SentryRequest {
    pub(crate) body: Body,
    action: Weak<ArmedShot>,
    seat: OverlaySeat,
    inbox: Weak<Mutex<WorldCommands>>,
}

impl SentryRequest {
    /// Advisory liveness at this instant. Play still owns final single-use admission.
    pub(crate) fn is_pending(&self) -> bool {
        self.inbox.upgrade().is_some_and(|inbox| {
            let inbox = inbox.lock().unwrap_or_else(|e| e.into_inner());
            inbox.object_input.live() && inbox.unit_overlay.seat == Some(self.seat)
                && self.action.strong_count() != 0
        })
    }
}

impl UnitOverlayLease {
    pub(crate) fn take_sentry_requests(&self) -> Vec<SentryRequest> {
        let Some(inbox) = self.inbox.upgrade() else { return Vec::new() };
        let mut inbox = inbox.lock().unwrap_or_else(|e| e.into_inner());
        if !inbox.object_input.live() || inbox.unit_overlay.seat != Some(self.seat) {
            return Vec::new();
        }
        inbox.unit_overlay.sentries.pending.drain(..)
            .filter(|(seat, _, action)| *seat == self.seat && action.strong_count() != 0)
            .map(|(seat, body, action)| SentryRequest { body, action, seat, inbox: self.inbox.clone() })
            .collect()
    }
}
