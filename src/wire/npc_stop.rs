//! clientwire W2.3: the classic client 0x59 before an NPC interaction (`WireCommand::NpcStop`, catalogue
//! `MakeEntityMove`).
//!
//! Send a 17-byte 0x59 with the NPC type, id and registry coordinates before a town NPC's 0x13.
//! The server stops the NPC if it is within 50 and has both `npc` and `interact` in monstats.
//! The client selects interactive menu classes and leaves the `npc` check to the server.
//! Movement and mode changes follow server updates including 0x6D.
//! One stop per interaction is assumed. The frequency during an approach is unknown.

use d2_gs::d2gs_messages::ClientMessage;

use super::commands::WireCommand;
use super::Wire;
use crate::world::ClientWorld;

impl Wire {
    /// play.rs HOOK before the 0x13 of NPC `npc`: the classic 0x59, or None for an unknown unit.
    pub fn npc_stop(&mut self, world: &ClientWorld, npc: u32) -> Option<ClientMessage> {
        self.command(&WireCommand::NpcStop { unit_id: npc }, world)
            .map_err(|why| eprintln!("clientwire: 0x59 for NPC {npc} not sent: {why:?}"))
            .ok()
    }
}
