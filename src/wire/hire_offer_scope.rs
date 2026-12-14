//! Ownership of the untagged hire-list rows in the normal NPC window.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Owner {
    pub npc: u32,
    pub spawn: u32,
    pub opened: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Batch {
    #[default]
    None,
    Queued,
    Awaiting,
    AwaitingHireRefresh,
    Receiving,
    Ready,
}

#[derive(Debug, Default)]
pub(super) struct Scope {
    owner: Option<Owner>,
    batch: Batch,
    serial: u64,
}

impl Scope {
    pub fn owner(&self) -> Option<Owner> {
        self.owner
    }

    /// A freshly accepted NPC menu follows the previous request's ordered server sends.
    pub fn accept(&mut self, owner: Owner) -> bool {
        if self.owner == Some(owner) {
            return false;
        }
        self.owner = Some(owner);
        self.batch = Batch::Queued;
        true
    }

    pub fn retire(&mut self) -> bool {
        self.batch = Batch::None;
        self.owner.take().is_some()
    }

    /// Reopen the same accepted NPC's dialog without overlapping its pending response.
    pub fn queue_refresh(&mut self, npc: u32) -> bool {
        if self.owner.is_none_or(|owner| owner.npc != npc)
            || matches!(self.batch, Batch::Queued | Batch::Awaiting | Batch::AwaitingHireRefresh)
        {
            return false;
        }
        self.batch = Batch::Queued;
        true
    }

    pub fn request_written(&mut self, npc: u32) -> bool {
        self.written(npc, Batch::Queued, Batch::Awaiting)
    }

    pub fn hire_written(&mut self, npc: u32) -> bool {
        if self.batch != Batch::Receiving && self.batch != Batch::Ready {
            return false;
        }
        self.written(npc, self.batch, Batch::AwaitingHireRefresh)
    }

    fn written(&mut self, npc: u32, from: Batch, awaiting: Batch) -> bool {
        if self.batch != from || self.owner.is_none_or(|owner| owner.npc != npc) {
            return false;
        }
        self.batch = awaiting;
        true
    }

    /// 0x4F is the start marker. The separate list reducer clears its rows.
    pub fn start(&mut self) -> bool {
        match self.batch {
            Batch::Awaiting | Batch::AwaitingHireRefresh => {
                self.serial += 1;
                self.batch = Batch::Receiving;
                true
            }
            Batch::Receiving | Batch::Ready => {
                self.batch = Batch::None;
                true
            }
            _ => false,
        }
    }

    /// The supported server queues all rows together. Once another frame arrives,
    /// the received list is still usable, but further unmarked rows are stale.
    pub fn observe_opcode(&mut self, opcode: u8) {
        if self.batch == Batch::Receiving && opcode != 0x4E {
            self.batch = Batch::Ready;
        } else if self.batch == Batch::AwaitingHireRefresh && opcode == 0x2A {
            // The refresh is queued before the transaction frame. Use that
            // boundary for offer admission only; it does not identify a hire.
            self.expire_hire_refresh();
        }
    }

    pub fn accepts_row(&self) -> bool {
        self.batch == Batch::Receiving
    }

    pub fn expire_hire_refresh(&mut self) {
        if self.batch == Batch::AwaitingHireRefresh {
            self.batch = Batch::None;
        }
    }

    pub fn request(&self) -> Option<u64> {
        matches!(self.batch, Batch::Receiving | Batch::Ready).then_some(self.serial)
    }
}
