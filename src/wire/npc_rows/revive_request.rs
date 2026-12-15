use d2_gs::{d2gs::WorldEvent, hirelings::{HirelingDeath, PET_TYPE_HIREABLE, PetPacket, PetSession}};

use super::revive_service::ReviveOwner;
use crate::{monster_view::ActorKey, world::SkillOwner};

/// One displayed request for the accepted NPC and witnessed death.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviveTicket {
    actor: ActorKey,
    opened: u32,
    death: u64,
}

struct Death {
    pet: u32,
    quote: HirelingDeath,
    removed: bool,
}

/// Allow resurrecting a mercenary that was already dead on game join (server sends S2C `0x9B`
/// with no prior living hireling or `0x7A` removal packet). `D2R_MERC_REVIVE_DEAD_ON_JOIN=0` disables.
fn dead_on_join_revive_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_MERC_REVIVE_DEAD_ON_JOIN").map_or(true, |v| v.trim() != "0"))
}

/// Request eligibility only. The pet reducer owns the quote and the revive service owns its wait.
#[derive(Default)]
pub struct ReviveRequests {
    player: Option<(u32, SkillOwner)>,
    death: Option<Death>,
    /// Dead-on-join `0x9B` quote received when no living hireling existed yet (or before `skill_owner` arrived).
    join_quote: Option<(HirelingDeath, u64)>,
    serial: u64,
    sent: Option<ReviveTicket>,
}

impl ReviveRequests {
    pub fn observe(&mut self, player: Option<(u32, SkillOwner)>, pets: &PetSession, event: &WorldEvent) {
        if self.player != player {
            let preserve_join = dead_on_join_revive_on() && self.player.is_none();
            self.player = player;
            self.death = None;
            self.sent = None;
            if !preserve_join {
                self.join_quote = None;
            }
        }
        if let WorldEvent::Pet(PetPacket::HirelingDied { name_string, revive_cost }) = *event {
            self.death = None;
            self.join_quote = None;
            self.sent = None;
            if name_string != 0xffff {
                if let Some((player_id, _)) = player
                    && let Some(local) = pets.local_hireling(player_id)
                {
                    if local.entry.name.is_some_and(|(_, name)| name == u32::from(name_string))
                        && let Some(serial) = self.serial.checked_add(1)
                    {
                        self.serial = serial;
                        self.death = Some(Death {
                            pet: local.entry.pet,
                            quote: HirelingDeath { name_string, revive_cost },
                            removed: false,
                        });
                    }
                } else if dead_on_join_revive_on()
                    && let Some(serial) = self.serial.checked_add(1)
                {
                    self.serial = serial;
                    self.join_quote = Some((HirelingDeath { name_string, revive_cost }, serial));
                }
            }
            return;
        }
        let Some((player, _)) = player else { return };
        let assignment = match event {
            WorldEvent::Pet(PetPacket::Hireling(a)) => Some((a.owner, a.pet_type, a.pet)),
            WorldEvent::Pet(PetPacket::Update { added: true, owner, pet_type, pet, .. }) => Some((*owner, *pet_type, *pet)),
            _ => None,
        };
        if assignment.is_some_and(|(owner, kind, _)| owner == player && kind == PET_TYPE_HIREABLE) {
            self.join_quote = None;
        }
        let Some(death) = self.death.as_mut() else { return };
        if !death.removed {
            // Pair the 0x9B death quote with the subsequent GUID-only 0x7A roster removal without
            // letting unrelated intervening combat/vitals/movement packets wipe the pending death.
            if matches!(event, WorldEvent::Pet(PetPacket::Update { added: false, pet, .. }) if *pet == death.pet) {
                death.removed = true;
            } else if assignment.is_some_and(|(owner, kind, pet)| pet == death.pet || (owner == player && kind == PET_TYPE_HIREABLE)) {
                self.death = None;
                self.sent = None;
            }
            return;
        }
        if assignment.is_some_and(|(owner, kind, pet)| pet == death.pet || (owner == player && kind == PET_TYPE_HIREABLE)) {
            self.death = None;
            self.sent = None;
        }
    }

    pub fn ticket(
        &self,
        owner: ReviveOwner,
        player: Option<(u32, SkillOwner)>,
        pets: &PetSession,
        quote: HirelingDeath,
    ) -> Option<ReviveTicket> {
        if let Some(death) = self.death.as_ref() {
            if !death.removed || death.quote != quote || self.player != player
                || player.map(|(id, _)| id) != Some(owner.player)
                || pets.entries().iter().any(|entry| {
                    entry.pet == death.pet || (entry.owner == owner.player && entry.pet_type == PET_TYPE_HIREABLE)
                })
            {
                return None;
            }
            let ticket = ReviveTicket { actor: owner.actor, opened: owner.opened, death: self.serial };
            return (self.sent != Some(ticket)).then_some(ticket);
        }
        if dead_on_join_revive_on()
            && let Some((jq, serial)) = self.join_quote
            && jq == quote
            && pets.last_death() == Some(quote)
            && player.map(|(id, _)| id) == Some(owner.player)
            && !pets.entries().iter().any(|entry| entry.owner == owner.player && entry.pet_type == PET_TYPE_HIREABLE)
        {
            let ticket = ReviveTicket { actor: owner.actor, opened: owner.opened, death: serial };
            return (self.sent != Some(ticket)).then_some(ticket);
        }
        None
    }

    pub fn mark_sent(&mut self, ticket: ReviveTicket) {
        self.sent = Some(ticket);
    }

    /// The server refused the sent request (`ReviveService::take_refused`): the same row may ask again, as the
    /// 1.14d client reopens the menu with the Resurrect option after the refusal text.
    pub fn rearm(&mut self) {
        self.sent = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::ClientWorld;
    use d2_gs::hirelings::HirelingAssign;
    use d2_gs::monsters::ServerUnitId;

    #[test]
    fn dead_on_join_merc_produces_revive_ticket_and_clears_on_spawn() {
        let mut reqs = ReviveRequests::default();
        let mut pets = PetSession::default();
        let mut world = ClientWorld::new("MercAudit");
        world.apply(&WorldEvent::PlayerAssigned { id: 1, class: 1, name: b"MercAudit\0".to_vec(), position: d2_gs::d2gs::Position { x: 5000, y: 5000 } });
        let player = world.player_id.zip(world.hud.skill_owner);
        assert!(player.is_some());

        let quote = HirelingDeath { name_string: 0x0407, revive_cost: 48_000 };
        let died_pkt = PetPacket::HirelingDied { name_string: quote.name_string, revive_cost: quote.revive_cost };
        // 0x9B arrives at join before skill_owner is confirmed and with no living hireling.
        pets.apply(&died_pkt);
        reqs.observe(None, &pets, &WorldEvent::Pet(died_pkt));

        let owner = ReviveOwner { actor: ActorKey { id: ServerUnitId(5), spawn: 1 }, opened: 1, player: 1 };
        let ticket = reqs.ticket(owner, player, &pets, quote).expect("dead-on-join merc must be resurrectable");
        reqs.mark_sent(ticket);
        assert_eq!(reqs.ticket(owner, player, &pets, quote), None, "duplicate send blocked");

        // Once the revived hireling spawns (0x81), ticket stays None.
        let spawn = PetPacket::Hireling(HirelingAssign {
            pet_type: PET_TYPE_HIREABLE,
            monster_class: 338,
            pet: 99,
            owner: 1,
            name_seed: 1234,
            name_string: u32::from(quote.name_string),
        });
        pets.apply(&spawn);
        reqs.observe(player, &pets, &WorldEvent::Pet(spawn));
        assert_eq!(reqs.ticket(owner, player, &pets, quote), None, "living merc clears revive ticket");
    }

    fn feed(reqs: &mut ReviveRequests, pets: &mut PetSession, player: Option<(u32, SkillOwner)>, packet: PetPacket) {
        pets.apply(&packet);
        reqs.observe(player, pets, &WorldEvent::Pet(packet));
    }

    /// The retained Kashya order: 0x81 names the owner's hireling, it dies with 0x9B (name, cost) and then the
    /// GUID-only 0x7A removal. Only then is a ticket offered, once per menu open; a refusal rearms it.
    #[test]
    fn revive_ticket_follows_the_owned_death_and_its_removal() {
        let mut reqs = ReviveRequests::default();
        let mut pets = PetSession::default();
        let mut world = ClientWorld::new("MercAudit");
        world.apply(&WorldEvent::PlayerAssigned { id: 2, class: 1, name: b"MercAudit\0".to_vec(), position: d2_gs::d2gs::Position { x: 5000, y: 5000 } });
        let player = world.player_id.zip(world.hud.skill_owner);
        assert!(player.is_some());
        let quote = HirelingDeath { name_string: 0x0D63, revive_cost: 480 };
        let assign = PetPacket::Hireling(HirelingAssign {
            pet_type: PET_TYPE_HIREABLE, monster_class: 271, pet: 12, owner: 2, name_seed: 7, name_string: u32::from(quote.name_string),
        });
        feed(&mut reqs, &mut pets, player, assign);
        let owner = ReviveOwner { actor: ActorKey { id: ServerUnitId(10), spawn: 1 }, opened: 1, player: 2 };
        assert_eq!(reqs.ticket(owner, player, &pets, quote), None, "a living hireling");

        feed(&mut reqs, &mut pets, player, PetPacket::HirelingDied { name_string: quote.name_string, revive_cost: quote.revive_cost });
        assert_eq!(reqs.ticket(owner, player, &pets, quote), None, "the quote waits for the roster removal");
        feed(&mut reqs, &mut pets, player, PetPacket::Update { added: false, pet_type: 0, monster_class: 0, owner: 0, pet: 12 });
        let ticket = reqs.ticket(owner, player, &pets, quote).expect("the owned death and its removal");

        // Another quote, another player or another player id is not this death.
        assert_eq!(reqs.ticket(owner, player, &pets, HirelingDeath { revive_cost: 481, ..quote }), None);
        assert_eq!(reqs.ticket(ReviveOwner { player: 3, ..owner }, player, &pets, quote), None);

        reqs.mark_sent(ticket);
        assert_eq!(reqs.ticket(owner, player, &pets, quote), None, "one request per open");
        let reopened = ReviveOwner { opened: 2, ..owner };
        assert!(reqs.ticket(reopened, player, &pets, quote).is_some(), "a new open may ask again");
        reqs.rearm();
        assert_eq!(reqs.ticket(owner, player, &pets, quote), Some(ticket), "a refusal lets the same row ask again");

        // The revival reassigns the hireling: no ticket afterwards.
        feed(&mut reqs, &mut pets, player, assign);
        assert_eq!(reqs.ticket(owner, player, &pets, quote), None);
    }

    /// A quote for another name or the 0x9B clear give no ticket. The player-death order of the 1.14d server
    /// (`PETS_FreeOrKillPetList`: the 0x7A removal, then the 0x9B quote) still offers one.
    #[test]
    fn revive_ticket_needs_the_named_hireling_and_takes_the_removal_first_order() {
        let world = {
            let mut world = ClientWorld::new("MercAudit");
            world.apply(&WorldEvent::PlayerAssigned { id: 2, class: 1, name: b"MercAudit\0".to_vec(), position: d2_gs::d2gs::Position { x: 5000, y: 5000 } });
            world
        };
        let player = world.player_id.zip(world.hud.skill_owner);
        let quote = HirelingDeath { name_string: 0x0D63, revive_cost: 480 };
        let owner = ReviveOwner { actor: ActorKey { id: ServerUnitId(10), spawn: 1 }, opened: 1, player: 2 };
        let assign = |name_string| PetPacket::Hireling(HirelingAssign {
            pet_type: PET_TYPE_HIREABLE, monster_class: 271, pet: 12, owner: 2, name_seed: 7, name_string,
        });
        let died = PetPacket::HirelingDied { name_string: quote.name_string, revive_cost: quote.revive_cost };
        let removed = PetPacket::Update { added: false, pet_type: 0, monster_class: 0, owner: 0, pet: 12 };

        // Another hireling name on the roster.
        let (mut reqs, mut pets) = (ReviveRequests::default(), PetSession::default());
        feed(&mut reqs, &mut pets, player, assign(0x0D64));
        feed(&mut reqs, &mut pets, player, died);
        feed(&mut reqs, &mut pets, player, removed);
        assert_eq!(reqs.ticket(owner, player, &pets, quote), None, "another name");

        // The 0x9B clear after the death retires it.
        let (mut reqs, mut pets) = (ReviveRequests::default(), PetSession::default());
        feed(&mut reqs, &mut pets, player, assign(u32::from(quote.name_string)));
        feed(&mut reqs, &mut pets, player, died);
        feed(&mut reqs, &mut pets, player, removed);
        feed(&mut reqs, &mut pets, player, PetPacket::HirelingDied { name_string: 0xffff, revive_cost: 0 });
        assert_eq!(reqs.ticket(owner, player, &pets, quote), None, "cleared quote");

        // Removal first, then the quote (the player's own death frees the hireling before quoting it).
        let (mut reqs, mut pets) = (ReviveRequests::default(), PetSession::default());
        feed(&mut reqs, &mut pets, player, assign(u32::from(quote.name_string)));
        feed(&mut reqs, &mut pets, player, removed);
        feed(&mut reqs, &mut pets, player, died);
        assert!(reqs.ticket(owner, player, &pets, quote).is_some(), "player-death order");
        feed(&mut reqs, &mut pets, player, assign(u32::from(quote.name_string)));
        assert_eq!(reqs.ticket(owner, player, &pets, quote), None, "revived");
    }

    /// Unrelated combat, vitals or keepalive packets between 0x9B and 0x7A must not wipe the pending
    /// death quote and leave the Resurrect row permanently disabled.
    #[test]
    fn revive_ticket_survives_intervening_events_between_death_quote_and_removal() {
        let mut world = ClientWorld::new("MercAudit");
        world.apply(&WorldEvent::PlayerAssigned {
            id: 2,
            class: 1,
            name: b"MercAudit\0".to_vec(),
            position: d2_gs::d2gs::Position { x: 5000, y: 5000 },
        });
        let player = world.player_id.zip(world.hud.skill_owner);
        let quote = HirelingDeath { name_string: 0x0D63, revive_cost: 480 };
        let owner = ReviveOwner { actor: ActorKey { id: ServerUnitId(10), spawn: 1 }, opened: 1, player: 2 };
        let assign = PetPacket::Hireling(HirelingAssign {
            pet_type: PET_TYPE_HIREABLE,
            monster_class: 271,
            pet: 12,
            owner: 2,
            name_seed: 7,
            name_string: u32::from(quote.name_string),
        });
        let died = PetPacket::HirelingDied { name_string: quote.name_string, revive_cost: quote.revive_cost };
        let removed = PetPacket::Update { added: false, pet_type: 0, monster_class: 0, owner: 0, pet: 12 };

        let (mut reqs, mut pets) = (ReviveRequests::default(), PetSession::default());
        feed(&mut reqs, &mut pets, player, assign);
        feed(&mut reqs, &mut pets, player, died);
        // Intervening vitals / keepalive arrive before the 0x7A removal packet.
        reqs.observe(
            player,
            &pets,
            &WorldEvent::Vitals {
                life: 100,
                mana: 50,
                stamina: 80,
                position: d2_gs::d2gs::Position { x: 5001, y: 5001 },
            },
        );
        reqs.observe(player, &pets, &WorldEvent::Motion(d2_gs::movement::ServerMotion::Pong { module: 0 }));
        assert_eq!(reqs.ticket(owner, player, &pets, quote), None, "still waits for 0x7A removal");
        feed(&mut reqs, &mut pets, player, removed);
        assert!(
            reqs.ticket(owner, player, &pets, quote).is_some(),
            "ticket must remain available once 0x7A arrives after unrelated traffic",
        );
    }
}
