//! The route of every typed 1.14d server message (W0.1 of the protod2gs wiring backlog).
//!
//! One arm per `ServerMessage` variant and no wildcard: a new variant does not compile until it has a route. A route
//! names its consumer: a `wire` module, a base module that the older `WorldEvent` decoders feed, an owner lane's
//! codec, or an explicit reason to ignore the message.

use d2_gs::d2gs_messages::ServerMessage;

/// A `wire` consumer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Consumer {
    /// 0x5A text (`event_text`, through `chat_view::MessageLog`).
    EventText,
    /// 0x26 chat and overhead text, 0x76 overhead clear (`chat_view`).
    Chat,
    /// 0x60, 0x82 town portals; 0x5F the player's portal flags (`portal_view`).
    Portal,
    /// 0x77, 0x78, 0x79, 0x92 player trade (`player_trade`).
    Trade,
    /// 0x8A NPC alert, 0x91 NPC speech flags, 0x4E / 0x4F hire list (`npc_services`).
    NpcServices,
    /// 0x53 time of day, 0x5E quest intro flags, 0x61 cinematic, 0x89 unique quest event (`quest_events`).
    QuestEvents,
    /// 0x20 player stats, 0x93 skill tab bonus, 0x57 / 0x98 / 0xA4 monster facts, 0x09 warps, 0x58,
    /// 0x40 / 0x42 / 0x7D item facts, 0x65 / 0x90 roster facts, 0x0B, 0x7E, 0x06 / 0xB4 session end (`unit_facts`).
    UnitFacts,
}

/// Where a message goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Wire(Consumer),
    /// Consumed through the older `WorldEvent` decoders by this base module.
    Base(&'static str),
    /// Consumed by an owner lane's codec and module.
    Owner(&'static str),
    /// Nothing to consume, for this reason.
    Ignored(&'static str),
}

/// The route of one message (module note).
pub fn route(message: &ServerMessage) -> Route {
    use Consumer::*;
    use ServerMessage as M;
    match message {
        M::GameLoading(_) => Route::Ignored("0x00: the load screen is driven by the join itself"),
        M::GameFlags(_) => Route::Base("d2_gs::d2gs::Session::flags (join)"),
        M::LoadSuccessful(_) => Route::Ignored("0x02: join acknowledgement, read by Session::connect"),
        M::LoadAct(_) => Route::Base("world.rs ActLoaded"),
        M::LoadComplete(_) => Route::Base("world.rs LoadComplete"),
        M::UnloadComplete(_) => Route::Base("world.rs UnloadComplete"),
        M::GameExitSuccessful(_) => Route::Wire(UnitFacts),
        M::RoomAdd(_) | M::RoomRemove(_) => Route::Base("world.rs Room (area_state)"),
        M::AssignWarp(_) => Route::Wire(UnitFacts),
        M::RemoveUnit(_) => Route::Base("world.rs Monster Removed; wire drops portals, overhead text, alerts"),
        M::GameHandshake(_) => Route::Wire(UnitFacts),
        M::PlayerMove(_) => Route::Owner("clientmove Movement (0x0F)"),
        M::Unused12(_) | M::Unused13(_) | M::Unused14(_) => Route::Ignored("unused in 1.14d (empty handler)"),
        M::Reassign(_) => Route::Base("world.rs Position (0x15)"),
        M::VitalsPrediction(_) => Route::Base("world.rs placed local vitals, movement and world feed"),
        M::GoldSmall(_) => Route::Base("world.rs Ui GoldGain"),
        M::AddExpByte(_) | M::AddExpWord(_) | M::AddExpDword(_) => Route::Base("world.rs ExperienceGain / stat 13"),
        M::StatByte(_) | M::StatWord(_) | M::StatDword(_) => Route::Base("world.rs Attribute"),
        M::UnitStat(_) => Route::Wire(UnitFacts),
        M::ItemOskill(_) | M::ItemSkill(_) => Route::Base("world.rs Skill (skill_packets)"),
        M::SetSkill(_) => Route::Base("world.rs SkillSelected"),
        M::Unused24(_) | M::Unused25(_) => Route::Ignored("unused in 1.14d (default no-op handler)"),
        M::Chat(_) => Route::Wire(Chat),
        M::NpcInfo(_) => Route::Base("play.rs npc_binding (npc_menu); wire clears the NPC's alert"),
        M::QuestInfo(_) => Route::Base("world.rs QuestInfo"),
        M::GameQuestInfo(_) => Route::Base("world.rs GameQuestFlags"),
        M::NpcTransaction(_) => Route::Base("merchant_trade.rs TradeResult"),
        M::SkillFrame(_) => Route::Ignored("0x2B: width 0 in 1.14d, never framed"),
        M::PlaySound(_) => Route::Base("item_sounds.rs UnitSound"),
        M::ItemStats(_) => Route::Base("live_items.rs ItemUse Stat"),
        M::UseStackableItem(_) | M::UseScroll(_) => Route::Base("inventory_actions.rs ItemUse"),
        M::ItemFlag(_) => Route::Wire(UnitFacts),
        M::ClearCursor(_) => Route::Wire(UnitFacts),
        M::Unused45(_) => Route::Ignored("unused in 1.14d (empty handler)"),
        M::Relator1(_) | M::Relator2(_) => Route::Wire(UnitFacts),
        M::MercForHire(_) | M::MercListStart(_) => Route::Wire(NpcServices),
        M::QuestSpecial(_) => Route::Base("world.rs QuestValues"),
        M::WorldObject(_) => Route::Base("world.rs Object (world_objects)"),
        M::QuestLog(_) => Route::Base("world.rs QuestLogStatus"),
        M::ActTimer(_) => Route::Wire(QuestEvents),
        M::Unused54(_) => Route::Ignored("unused in 1.14d"),
        M::MonsterKind(_) => Route::Wire(UnitFacts),
        M::UnitActionResult(_) => Route::Wire(UnitFacts),
        M::CreatePlayer(_) => Route::Base("world.rs PlayerAssigned"),
        M::GameEvent(_) => Route::Wire(EventText),
        M::PlayerJoined(_) | M::PlayerLeft(_) => Route::Base("world.rs Roster (party_roster)"),
        M::QuestItemState(_) => Route::Base("world.rs QuestStatus"),
        M::QuestIntroFlags(_) => Route::Wire(QuestEvents),
        M::PortalFlags(_) => Route::Wire(Portal),
        M::TownPortalState(_) => Route::Wire(Portal),
        M::Cinematic(_) => Route::Wire(QuestEvents),
        M::InteractionTarget(_) => Route::Base("world.rs InteractionStopped"),
        M::WaypointMenu(_) => Route::Base("world.rs WaypointMenu"),
        M::PlayerKillCount(_) => Route::Wire(UnitFacts),
        M::Unused66(_) => Route::Ignored("unused in 1.14d (bare return)"),
        M::NpcMove(_) | M::NpcMoveToTarget(_) | M::NpcState(_) | M::NpcAtTarget(_) | M::NpcAction(_)
        | M::NpcAttack(_) | M::NpcStop(_) => Route::Base("monsters.rs Monster"),
        M::Unused6e(_) | M::Unused6f(_) | M::Unused70(_) | M::Unused71(_) | M::Unused72(_) => {
            Route::Ignored("unused in 1.14d (default no-op handler)")
        }
        M::Missile(_) => Route::Owner("clientsorc casts (0x73)"),
        M::PartyInfo(_) => Route::Base("world.rs Roster (0x75)"),
        M::PlayerInProximity(_) => Route::Wire(Chat),
        M::TradeAction(_) => Route::Wire(Trade),
        M::TradeAccepted(_) => Route::Wire(Trade),
        M::TradeGold(_) => Route::Wire(Trade),
        M::PetUpdate(_) => Route::Base("world.rs Pet"),
        M::SkillHotkey(_) => Route::Base("world.rs SkillHotkey"),
        M::SetItemState(_) => Route::Wire(UnitFacts),
        M::LoadMonsterCofs(_) => Route::Wire(UnitFacts),
        M::AllyPartyInfo(_) => Route::Base("world.rs Pet / Roster (0x7F)"),
        M::AssignMerc(_) => Route::Base("world.rs Pet (0x81)"),
        M::PortalOwner(_) => Route::Wire(Portal),
        M::UniqueEvent(_) => Route::Wire(QuestEvents),
        M::NpcWantsInteract(_) => Route::Wire(NpcServices),
        M::PlayerRelation(_) | M::RelationUpdate(_) | M::AssignParty(_) => Route::Base("world.rs Roster"),
        M::PartyAutomap(_) => Route::Wire(UnitFacts),
        M::ActNpcFlags(_) => Route::Wire(NpcServices),
        M::TradeUnit(_) => Route::Wire(Trade),
        M::SkillTabBonus(_) => Route::Wire(UnitFacts),
        M::BaseSkillLevels(_) => Route::Base("world.rs Skill (0x94)"),
        M::Vitals(_) => Route::Base("world.rs Vitals (0x95)"),
        M::WalkVerify(_) => Route::Base("world.rs WalkVerified (0x96)"),
        M::WeaponSwitch(_) => Route::Base("world.rs Ui WeaponSwitch (0x97)"),
        M::MinionSpawn(_) => Route::Wire(UnitFacts),
        M::MercReviveCost(_) | M::MercStatByte(_) | M::MercStatWord(_) | M::MercStatDword(_)
        | M::MercAddExpByte(_) | M::MercAddExpWord(_) => Route::Base("world.rs Pet (hirelings)"),
        M::ItemWorld(_) | M::ItemOwned(_) => Route::Base("world.rs Item (live_items)"),
        M::QueueSkillEvent(_) | M::QueueSkillStop(_) => Route::Owner("clientsorc casts (0xA3 / 0xA5)"),
        M::MonsterPrecache(_) => Route::Wire(UnitFacts),
        M::RuneRecord(_) => Route::Ignored("0xA6: no 1.14d sender writes it"),
        M::DelayedState(_) | M::SetState(_) | M::EndState(_) | M::AddState(_) => {
            Route::Base("world.rs UnitState (resistance_feed)")
        }
        M::UnitHeal(_) => Route::Base("monsters.rs Monster (0xAB)"),
        M::AssignNpc(_) => Route::Base("monsters.rs Monster (0xAC)"),
        M::UnknownAd(_) => Route::Ignored("0xAD: unknown payload, width 0 in 1.14d, never framed"),
        M::Warden(_) => Route::Ignored("0xAE: Warden request, this client runs no Warden module"),
        M::CompressionInfo(_) => Route::Ignored("0xAF: read by Session::connect"),
        M::UnusedB1(_) => Route::Ignored("0xB1: width 0, never sent"),
        M::GameListEntry(_) | M::SavePart(_) => Route::Ignored("0xB2 / 0xB3: realm-side, not sent in a game session"),
        M::SystemError(_) => Route::Wire(UnitFacts),
        M::Cast(_) => Route::Owner("clientsorc casts / monsters.rs (Cast)"),
        M::Motion(_) => Route::Owner("clientmove movement (Motion)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_gs::d2gs_messages::{Status, S2C_CATALOGUE};

    #[test]
    fn unknown_ad_and_warden_are_ignored_without_side_effects() {
        use crate::wire::{Facts, Wire};
        use crate::world::ClientWorld;

        // The catalogue can decode a complete 0xAD even though the 1.14d stream cannot frame it.
        let ad = ServerMessage::decode(&[0xAD, 1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        let ae = ServerMessage::decode(&[0xAE, 1, 0, 0x42]).unwrap();
        let world = ClientWorld::new("Sage");
        let facts = Facts { world: &world, now_ms: 0 };
        let mut wire = Wire::default();
        let before = wire.revision;
        for (message, label) in [(ad, "0xAD: unknown"), (ae, "0xAE: Warden")] {
            assert!(matches!(route(&message), Route::Ignored(reason) if reason.starts_with(label)));
            assert!(wire.on_message(&message, &facts).is_empty());
            assert!(wire.outgoing.is_empty());
            assert_eq!(wire.revision, before);
        }
    }

    /// Every fixed-width catalogue id decodes from a zero payload and has a route; the variable ids are covered by the
    /// live fixture test (`live_tests`). A route is never empty.
    #[test]
    fn every_fixed_catalogue_id_has_a_route() {
        let mut routed = 0;
        let mut undecoded = Vec::new();
        for entry in S2C_CATALOGUE.iter().filter(|e| e.width > 0 && e.status != Status::Size0) {
            let mut frame = vec![0u8; entry.width as usize];
            frame[0] = entry.opcode;
            match ServerMessage::decode(&frame) {
                Ok(message) => {
                    let r = route(&message);
                    if let Route::Base(s) | Route::Owner(s) | Route::Ignored(s) = r {
                        assert!(!s.is_empty(), "0x{:02x}", entry.opcode);
                    }
                    if entry.status == Status::Unused {
                        assert!(matches!(r, Route::Ignored(_)), "unused 0x{:02x} routed to {r:?}", entry.opcode);
                    }
                    routed += 1;
                }
                Err(_) => undecoded.push(entry.opcode),
            }
        }
        // Owner codecs refuse a zero frame for a few ids (for example a zero unit type); they are routed as Cast or
        // Motion whatever their payload is.
        assert!(routed > 100, "{routed} fixed ids routed; undecoded {undecoded:02x?}");
    }
}
