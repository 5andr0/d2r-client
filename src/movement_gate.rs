//! crates/client-split: the gate-roof 1210 probes on the movement lane (moved unchanged from
//! `play::movement::MovementLane`). The lane is a library type and the gate drivers (gate_*.rs) stay in the bin,
//! so the two methods are an extension trait here; play.rs imports it and calls them as before.

use d2_gs::d2gs::Position;

use crate::play::movement::{MovementLane, WALK_PATH_MASK};

pub(crate) trait MovementGate {
    fn unit_block(&self, from: Position, goal: Position, now: u64) -> Option<crate::gate_block::UnitBlock>;
    fn sidestep(&self, from: Position, goal: Position, now: u64) -> Option<[u16; 2]>;
}

impl MovementGate for MovementLane {
    /// gate-roof 1210 (test driver probe, `crate::gate_block`): whether the live units' presence keeps a run from
    /// the confirmed cell `from` toward `goal` on that cell (the server path with the walk mask, with and without the
    /// units). None without a plan grid or when not blocked by units.
    /// The lane plans a send from the drawn hero's start sub-tile ([`MovementLane::start_cell`]), which can be a
    /// sub-tile off the confirmed cell, so the block is probed from the confirmed cell, then from that start sub-tile.
    fn unit_block(&self, from: Position, goal: Position, now: u64) -> Option<crate::gate_block::UnitBlock> {
        let planner = self.planner.as_ref()?;
        let units = self.units.presence_without(now, None);
        let probe = |cell: [u16; 2]| crate::gate_block::unit_block(planner, cell, [goal.x, goal.y], WALK_PATH_MASK, &units);
        probe([from.x, from.y]).or_else(|| {
            let start = self.start_cell(self.predicted(now)?, WALK_PATH_MASK, now);
            (start != [from.x, from.y]).then(|| probe(start)).flatten()
        })
    }

    /// gate-roof 1210: the sidestep of a unit block without Teleport (`crate::gate_block::sidestep`).
    fn sidestep(&self, from: Position, goal: Position, now: u64) -> Option<[u16; 2]> {
        let planner = self.planner.as_ref()?;
        crate::gate_block::sidestep(planner, [from.x, from.y], [goal.x, goal.y], WALK_PATH_MASK, &self.units.presence_without(now, None))
    }
}
