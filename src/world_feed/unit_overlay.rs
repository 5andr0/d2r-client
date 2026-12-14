//! Presentation-only custody of one-shot cues in the session's ordered world inbox.

use super::WorldIdentity;
use crate::wire::unit_overlay_visual::OverlayCommand;

pub(super) const MAX_PENDING: usize = 128;

/// Metadata stamped on the world snapshot. Only the ordered inbox carries overlay commands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnitOverlayWorld {
    pub(super) identity: WorldIdentity,
    epoch: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct OverlaySeat(u64);

impl OverlaySeat {
    /// The seat's serial, to notice a new seat.
    pub(super) fn serial(self) -> u64 { self.0 }
}

#[derive(Clone, Copy, Debug)]
pub struct QueuedOverlay(pub(super) OverlaySeat, pub(super) OverlayCommand);

#[derive(Debug, Default)]
pub(super) struct OrderedOverlays {
    serial: u64,
    pub(super) world: Option<UnitOverlayWorld>,
    pub(super) seat: Option<OverlaySeat>,
    pub(super) sentries: super::sentries::SentryQueue,
    pending: Vec<OverlayCommand>,
    overflow: bool,
}

impl OrderedOverlays {
    fn next(&mut self) -> u64 {
        self.serial = self.serial.checked_add(1).expect("session overlay serial exhausted");
        self.serial
    }

    pub(super) fn set_world(&mut self, identity: Option<WorldIdentity>) {
        self.suspend();
        self.world = identity.map(|identity| UnitOverlayWorld { identity, epoch: self.next() });
    }

    pub(super) fn attach(&mut self, previous: Option<OverlaySeat>) -> (OverlaySeat, bool) {
        if let Some(seat) = self.seat.filter(|seat| Some(*seat) == previous) {
            return (seat, false);
        }
        self.suspend();
        let seat = OverlaySeat(self.next());
        self.seat = Some(seat);
        (seat, true)
    }

    pub(super) fn suspend(&mut self) {
        self.seat = None;
        self.sentries.clear();
        self.pending.clear();
        self.overflow = false;
    }

    pub(super) fn offer(&mut self, stamped: QueuedOverlay) {
        if Some(stamped.0) != self.seat || self.overflow {
            return;
        }
        if self.pending.len() == MAX_PENDING {
            self.pending.clear();
            self.overflow = true;
        } else {
            self.pending.push(stamped.1);
        }
    }

    pub(super) fn drain(&mut self, new_seat: bool) -> Vec<OverlayCommand> {
        if new_seat || std::mem::take(&mut self.overflow) {
            return vec![OverlayCommand::Reset];
        }
        std::mem::take(&mut self.pending)
    }
}
