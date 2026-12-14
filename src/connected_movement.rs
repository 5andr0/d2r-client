//! Local walk requests use the same placement that drives the world camera.

use crate::world::ClientWorld;
use crate::world_feed::WorldIdentity;
use d2_gs::d2gs::{Command, Position};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfirmedHero {
    pub world: WorldIdentity,
    pub player: u32,
    pub class: u8,
    pub position: Position,
}

impl ConfirmedHero {
    pub fn read(world: &ClientWorld, identity: Option<WorldIdentity>) -> Option<Self> {
        Some(Self {
            world: identity?,
            player: world.player_id?,
            class: world.hud.class?,
            position: world.position?,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorldWalk {
    pub world: WorldIdentity,
    pub player: u32,
    pub destination: Position,
}

impl WorldWalk {
    pub fn from_ground(hero: ConfirmedHero, destination: Position) -> Self {
        Self { world: hero.world, player: hero.player, destination }
    }

    pub fn command(self, hero: Option<ConfirmedHero>) -> Option<Command> {
        let hero = hero?;
        (self.world == hero.world && self.player == hero.player && self.destination != hero.position)
            .then_some(Command::Walk(self.destination))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ground_walk_is_a_server_request_and_rechecks_the_local_player() {
        let hero = ConfirmedHero {
            world: WorldIdentity { act: 0, area: 1, seed: 19 },
            player: 5,
            class: 1,
            position: Position { x: 4420, y: 5620 },
        };
        let dest = Position { x: 4537, y: 5657 };
        let walk = WorldWalk::from_ground(hero, dest);
        let mut wire = Vec::new();
        walk.command(Some(hero)).unwrap().write(&mut wire).unwrap();
        assert_eq!(wire, [0x01, 0xb9, 0x11, 0x19, 0x16]);
        assert_eq!(walk.command(None), None);
        assert_eq!(walk.command(Some(ConfirmedHero { player: 6, ..hero })), None);
        assert_eq!(walk.command(Some(ConfirmedHero { position: dest, ..hero })), None);
        let next_world = WorldIdentity { act: 1, area: 40, ..hero.world };
        assert_eq!(walk.command(Some(ConfirmedHero { world: next_world, ..hero })), None);
    }
}
