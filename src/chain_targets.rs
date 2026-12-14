//! sorc-skills2 (CL1.skill-53): the server monsters the connected client publishes to the host as Chain Lightning
//! targets (`d2r_render::map_particles::castapi::units::set_connected_targets`).
//!
//! The host's chain (`chainlightning`) chooses the smallest unit GUID above the previous hit within the
//! radius. D2R parity is unconfirmed. The offline monster registry is empty in a connected world, so each
//! jump needs the live targets published here.
//!
//! Presentation only: the server owns the hits, the damage and the deaths. A candidate here is a monster the world
//! confirmed alive that is not an ally of the player:
//! - not in the pet list (`0x7A` / `0x81`: hireling, Hydra heads, golems, skeletons, revives, Valkyrie, ...);
//! - no `0xAC` stored owner (Amazon Decoy and other owned units);
//! - not a town NPC entity (`character/npc`).
//! Other players' pets are not in this client's pet list (the server sends `0x7A` to the owner): a client limitation
//! of the 1.14d wire; in a multiplayer game they are chain candidates.
//!
//! The list holds living monsters only. The engine
//! remembers the list published at each Chain Lightning press (`units::note_press`); a unit of that press set
//! whose DEATH / DEAD reaches the external store during the cast stays a drawn candidate of that cast for one hit
//! (`units::kept_targets`), so the drawn chain still starts on the first target the server killed.

/// What the filter reads of one registry unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChainFacts {
    pub server_id: u32,
    pub spawn: u32,
    pub alive: bool,
    /// monstats2 `SizeX` (footprint, sub-tiles), when the catalog has it.
    pub size_x: Option<i32>,
    /// The unit is in the pet list.
    pub pet: bool,
    /// The server stored an owner for the unit (`0xAC`).
    pub owned: bool,
    /// The installed HD entity is a town NPC.
    pub npc: bool,
}

/// Footprint when monstats2 gives none (AUTHORED: the common size 2, a "plus" footprint).
pub const DEFAULT_SIZE: u8 = 2;

/// The external-unit key of a server unit (`d2r_render::world_frame::server_key`: spawn << 32 | id).
pub fn key(spawn: u32, server_id: u32) -> Option<u64> {
    (spawn < 1 << 30).then(|| (u64::from(spawn) << 32) | u64::from(server_id))
}

/// The chain candidates: (external-unit key, footprint 1..=3).
pub fn targets(units: impl IntoIterator<Item = ChainFacts>) -> Vec<(u64, u8)> {
    units
        .into_iter()
        .filter(|u| u.alive && !u.pet && !u.owned && !u.npc)
        .filter_map(|u| {
            let size = u.size_x.and_then(|s| u8::try_from(s.clamp(1, 3)).ok()).unwrap_or(DEFAULT_SIZE);
            Some((key(u.spawn, u.server_id)?, size))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(server_id: u32) -> ChainFacts {
        ChainFacts { server_id, spawn: 1, alive: true, size_x: Some(2), pet: false, owned: false, npc: false }
    }

    #[test]
    fn only_living_hostile_monsters_are_chain_targets() {
        let units = [
            facts(10),
            ChainFacts { alive: false, ..facts(11) },
            ChainFacts { pet: true, ..facts(12) },
            ChainFacts { owned: true, ..facts(13) },
            ChainFacts { npc: true, ..facts(14) },
            ChainFacts { size_x: Some(5), spawn: 3, ..facts(15) },
            ChainFacts { size_x: None, ..facts(16) },
            ChainFacts { spawn: 1 << 30, ..facts(17) },
        ];
        assert_eq!(targets(units), vec![(1 << 32 | 10, 2), (3 << 32 | 15, 3), (1 << 32 | 16, DEFAULT_SIZE)]);
    }

    #[cfg(feature = "world")]
    #[test]
    fn key_matches_the_host_key() {
        assert_eq!(key(7, 0x5102), d2r_render::world_frame::server_key(7, 0x5102));
        assert_eq!(key(1 << 30, 1), d2r_render::world_frame::server_key(1 << 30, 1));
    }
}
