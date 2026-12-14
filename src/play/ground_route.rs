//! Session-local acceptance of a physical ground press. Only Play owns accepted legs.
use crate::presentation::{GroundLeg, GroundPress, GroundRouteOffer, GroundWriteResult};
use d2_gs::{d2gs::Position, movement::MoveCommand};

#[derive(Clone, Copy, Debug)]
pub struct GroundQueued {
    pub offer: GroundRouteOffer,
    /// Only the original free physical press. Replans can also have no predecessor.
    pub fresh: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GroundLive {
    /// Last physical down edge in this session. Release leaves its number in place.
    pub last_edge: u64,
    pub press: Option<GroundPress>,
    pub pending: Option<GroundRouteOffer>,
    /// Leg still held after the producer has consumed its write acknowledgement.
    pub retained: Option<GroundLeg>,
}

impl GroundLive {
    fn offers(self, offer: GroundRouteOffer) -> bool {
        self.last_edge == offer.leg.press.edge && self.press == Some(offer.leg.press) && self.pending == Some(offer)
    }
}

#[derive(Default, Debug)]
pub struct Receiver {
    pub assignment: u64,
    pub accepted: Option<GroundRouteOffer>,
    consumed: u64,
}

pub struct PendingWrite(GroundRouteOffer);

pub enum Admission {
    Denied,
    Tap,
    Offered(PendingWrite),
}

impl Receiver {
    pub fn retire_assignment(&mut self) {
        self.assignment += 1;
        self.accepted = None;
    }

    pub fn reconcile(&mut self, live: GroundLive) {
        self.accepted = self.accepted.filter(|accepted| {
            live.last_edge == accepted.leg.press.edge && live.press == Some(accepted.leg.press) && match live.pending {
                Some(next) => next == *accepted || next.predecessor == Some(accepted.leg),
                None => live.retained == Some(accepted.leg),
            }
        });
    }

    pub fn admit(
        &mut self, queued: GroundQueued, live: GroundLive, point: Option<(Position, bool, u64)>,
        player: Option<u32>, placement: u64,
    ) -> Admission {
        self.reconcile(live);
        let offer = queued.offer;
        let press = offer.leg.press;
        if offer.leg.serial <= self.consumed || Some(press.player) != player
            || press.placement_epoch != placement || press.assignment != self.assignment
        {
            return Admission::Denied;
        }
        let current = live.offers(offer);
        let released_tap = queued.fresh && offer.predecessor.is_none() && live.last_edge >= press.edge
            && live.press != Some(press);
        if !current && !released_tap {
            return Admission::Denied;
        }
        self.consumed = offer.leg.serial;
        let previous = self.accepted.take();
        if point != Some((offer.end, offer.run, placement)) {
            return Admission::Denied;
        }
        if !current {
            return Admission::Tap;
        }
        if let Some(pred) = offer.predecessor {
            let matches = previous.is_some_and(|p| !p.reached && pred == p.leg && pred.press == press
                && p.cursor == offer.cursor && p.goal == offer.goal);
            if queued.fresh || !matches {
                return Admission::Denied;
            }
        }
        Admission::Offered(PendingWrite(offer))
    }

    pub fn finish(
        &mut self, pending: PendingWrite, live: GroundLive, outcome: GroundWriteResult,
    ) -> GroundWriteResult {
        let offer = pending.0;
        if self.consumed != offer.leg.serial || self.assignment != offer.leg.press.assignment || !live.offers(offer) {
            return GroundWriteResult::Denied;
        }
        self.accepted = match outcome {
            GroundWriteResult::Written { end, run } if (end, run) == (offer.end, offer.run) => Some(offer),
            _ => None,
        };
        outcome
    }
}

pub fn point_result(command: &MoveCommand, written: bool) -> GroundWriteResult {
    match (written, command) {
        (true, MoveCommand::Walk(end)) => GroundWriteResult::Written { end: *end, run: false },
        (true, MoveCommand::Run(end)) => GroundWriteResult::Written { end: *end, run: true },
        _ => GroundWriteResult::Denied,
    }
}
