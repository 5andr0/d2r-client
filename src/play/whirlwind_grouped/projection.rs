//! Private client-side projection. Only the local reducer produces this input.
use super::super::owner_whirlwind::{Fact, OwnerScope, Receipt};
use super::clock::owner_pose::{Assignment, Edge, PoseReceipt, Write};

pub fn assignment(s: OwnerScope) -> Assignment {
    Assignment {
        connection: s.connection,
        world: s.world,
        player: s.player,
        assignment: s.assignment,
        placement: s.placement,
    }
}

pub fn project(r: Receipt) -> Option<PoseReceipt> {
    let edge = match r.fact {
        Fact::Admitted => Edge::Admit,
        Fact::StateRemoved | Fact::Retired => Edge::Release,
        Fact::StoppedFollowing | Fact::ConfirmedPoint { .. } | Fact::TerminalObservation(_) => {
            return None;
        }
    };
    Some(PoseReceipt {
        write: Write {
            owner: assignment(r.attempt.scope),
            ordinal: r.attempt.written_at,
        },
        ordinal: r.ordinal,
        edge,
    })
}
