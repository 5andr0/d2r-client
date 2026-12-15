//! The game's player roster for the Party screen ([`crate::presentation`] `party`), built from what the server
//! published this session. Owned by player-companions; play.rs publishes it once per network loop turn.
//!
//! Sources:
//! - Roster, levels, parties, relation flags and party states: `ClientWorld::party`
//!   (`d2_gs::party_roster::PartyRoster`, frames 0x5B / 0x5C / 0x75 / 0x8B / 0x8C / 0x8D). D2R parity is unverified.
//! - The local player is the roster's local GUID (the client's 0x59 assignment). The classic server sends the
//!   joining client a 0x5B for itself too; it is left out of the listed members (ui `party_panel` HYPOTHESIS) and
//!   gives `local_party`.
//! - Per member: the local player's relation flags toward it (`PartyRoster::flags(local, member)`: loot, squelch,
//!   hostile), its hostile flag toward the local player (`flags(member, local)`, 0x8C only), and the local player's
//!   party state toward it (0x75 / 0x8B). A value no message gave stays None; nothing is estimated.
//! - `d2_gs::party_roster::hardcore_game` reads bit 0x800 of the join's 0x01 arena flags
//!   (`d2gs::GameFlags::flags`). We assume it matches the local character's hardcore flag.
//!   D2R parity is unverified. Missing game flags leave it unknown, including in the offline preview
//!   and [`PartyViews::default`].
//! - No game name or password: this client joins by realm ticket and is never told them (UNRESOLVED).
use std::sync::Arc;

use d2_gs::party_roster::{relation, PartyRoster, PartyState};

use crate::world::ClientWorld;

/// One other player (module note).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartyMemberView {
    pub player: u32,
    /// The 0x5B class id (`playerclass.txt` row order without the Expansion row).
    pub class: u8,
    pub name: String,
    pub level: u16,
    /// None: no party.
    pub party: Option<u16>,
    pub state: Option<PartyState>,
    /// The local player's relation flags toward this player; None: not published.
    pub flags: Option<u16>,
    /// This player's flags toward the local player; None: not published.
    pub flags_to_you: Option<u16>,
    /// Confirmed area level id from S2C 0x7F, unknown until sent.
    pub area: Option<u16>,
}

impl PartyMemberView {
    fn flag(flags: Option<u16>, bit: u16) -> Option<bool> {
        flags.map(|f| f & bit != 0)
    }
    pub fn loot(&self) -> Option<bool> {
        Self::flag(self.flags, relation::LOOT)
    }
    pub fn squelch(&self) -> Option<bool> {
        Self::flag(self.flags, relation::SQUELCH)
    }
    pub fn hostile(&self) -> Option<bool> {
        Self::flag(self.flags, relation::HOSTILE)
    }
    pub fn hostile_to_you(&self) -> Option<bool> {
        Self::flag(self.flags_to_you, relation::HOSTILE)
    }
}

/// The published roster.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartyView {
    /// The roster revision this view was built from.
    pub revision: u64,
    pub local: u32,
    /// The local player's party; None: no party (or no 0x5B for the local player yet).
    pub local_party: Option<u16>,
    /// The other players in 0x5B order.
    pub members: Vec<PartyMemberView>,
    /// The game's hardcore flag from the join's 0x01 game flags; None without them (module note).
    pub hardcore: Option<bool>,
}

impl PartyView {
    pub fn aim_ally(&self, player: u32) -> bool {
        self.local_party.is_some_and(|party| self.members.iter().any(|member| {
            member.player == player && member.party == Some(party)
                && member.hostile() != Some(true) && member.hostile_to_you() != Some(true)
        }))
    }
}

/// Recheck a rendered recipient against the live party, generation and position.
pub fn aim_ally_position(
    roster: &PartyRoster,
    players: &crate::play::movement::others::OthersTracker,
    id: u32,
    generation: u32,
) -> Option<d2_gs::d2gs::Position> {
    use crate::play::movement::others::OtherLife;

    let local = roster.local()?;
    let party = roster.member(local)?.party()?;
    let member = roster.member(id)?;
    let unit = players.units.get(&id)?;
    let hostile = |from, to| roster.flags(from, to).is_some_and(|flags| flags & relation::HOSTILE != 0);
    (id != local && generation != 0 && unit.generation == generation && unit.life == OtherLife::Alive
        && unit.corpse_of.is_none() && member.party() == Some(party)
        && member.class == unit.class && member.name.as_bytes().eq_ignore_ascii_case(&unit.name)
        && !hostile(local, id) && !hostile(id, local))
        .then_some(unit.confirmed)
}

/// The view of a roster; None before the local player is known. `hardcore`: the game's flag (module note).
pub fn view(roster: &PartyRoster, hardcore: Option<bool>) -> Option<PartyView> {
    view_with_areas(roster, hardcore, |_| None)
}

/// Roster view enriched with confirmed S2C 0x7F per-player area level ids.
/// Area updates are only sent by the server for members in the local player's party, so an
/// unpartied or other-party member never displays a stale cached area from an earlier party.
pub fn view_with_areas(roster: &PartyRoster, hardcore: Option<bool>, area_of: impl Fn(u32) -> Option<u16>) -> Option<PartyView> {
    let local = roster.local()?;
    let all = roster.members();
    let local_party = all.iter().find(|m| m.player == local).and_then(|m| m.party());
    let members = all
        .into_iter()
        .filter(|m| m.player != local)
        .map(|m| {
            let same_party = local_party.is_some() && m.party() == local_party;
            PartyMemberView {
                player: m.player,
                class: m.class,
                level: m.level,
                party: m.party(),
                state: m.party_state.map(PartyState::from_raw),
                flags: roster.flags(local, m.player),
                flags_to_you: roster.flags(m.player, local),
                area: same_party.then(|| area_of(m.player)).flatten(),
                name: m.name,
            }
        })
        .collect();
    Some(PartyView { revision: roster.revision(), local, local_party, members, hardcore })
}

/// AUTHORED offline roster for `--ui-preview` (`D2R_CLIENT_OFFLINE_PARTY=1`, presentation's offline snapshot): three
/// other players, two of them in the local player's party. Not game data and never used online.
pub fn offline_sample() -> PartyView {
    let m = |player, class, name: &str, level, party, state, flags| PartyMemberView {
        player,
        class,
        name: name.to_string(),
        level,
        party,
        state: Some(state),
        flags: Some(flags),
        flags_to_you: Some(0),
        area: None,
    };
    PartyView {
        revision: 0,
        local: 1,
        local_party: Some(0),
        members: vec![
            m(2, 3, "Paly", 24, Some(0), PartyState::InParty, 0),
            m(3, 2, "Necro", 12, Some(0), PartyState::InParty, relation::SQUELCH),
            m(4, 1, "Sorc", 30, None, PartyState::CanInvite, 0),
        ],
        hardcore: None,
    }
}

/// Republishes only when the roster or member area map changed (one `Arc` per change).
#[derive(Default)]
pub struct PartyViews {
    cache: Option<Arc<PartyView>>,
    /// The game's hardcore flag (module note); None for a publisher made without game flags.
    hardcore: Option<bool>,
    area_revision: u64,
}

impl PartyViews {
    /// The publisher of the joined game: its hardcore flag from the server's 0x01 game flags (module note).
    pub fn for_game(flags: &d2_gs::d2gs::GameFlags) -> Self {
        Self { cache: None, hardcore: Some(d2_gs::party_roster::hardcore_game(flags)), area_revision: 0 }
    }

    pub fn publish(&mut self, world: &ClientWorld) -> Option<Arc<PartyView>> {
        let area_rev = world.ally_life.area_revision();
        let fresh = self.cache.as_ref().is_some_and(|v| {
            v.revision == world.party.revision()
                && Some(v.local) == world.party.local()
                && self.area_revision == area_rev
        });
        if !fresh {
            self.area_revision = area_rev;
            self.cache = view_with_areas(&world.party, self.hardcore, |p| world.ally_life.level(p)).map(Arc::new);
        }
        self.cache.clone()
    }

    #[cfg(test)]
    fn publish_roster(&mut self, roster: &PartyRoster) -> Option<Arc<PartyView>> {
        let fresh = self.cache.as_ref().is_some_and(|v| v.revision == roster.revision() && Some(v.local) == roster.local());
        if !fresh {
            self.cache = view(roster, self.hardcore).map(Arc::new);
        }
        self.cache.clone()
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic frames passed through the protocol decoder.
    use super::*;
    use d2_gs::party_roster::{decode, Decoded, RosterPacket, NO_PARTY, SRV_PARTY_ASSIGN, SRV_PARTY_STATE, SRV_PLAYER_JOIN, SRV_PLAYER_LEFT, SRV_RELATION};

    fn packet(bytes: &[u8]) -> RosterPacket {
        match decode(bytes) {
            Decoded::Frame(Some(p), n) if n == bytes.len() => p,
            other => panic!("{other:?}"),
        }
    }

    fn join(player: u32, class: u8, name: &str, level: u16, party: u16) -> RosterPacket {
        packet(&join_frame(player, class, name, level, party))
    }

    #[test]
    fn ally_aim_resolves_only_the_rendered_living_party_incarnation() {
        use crate::play::movement::others::{OtherLife, OthersTracker};
        use d2_gs::d2gs::{Position, WorldEvent};

        let mut roster = PartyRoster::new();
        roster.set_local(2);
        roster.apply(&join(2, 1, "Sage", 18, 5));
        roster.apply(&join(42, 3, "Paly", 6, 5));
        let mut players = OthersTracker::default();
        let point = Position { x: 90, y: 120 };
        let assigned = WorldEvent::PlayerAssigned { id: 42, name: b"Paly".to_vec(), class: 3, position: point };
        players.observe(&assigned, Some(2), true, &|_| None, 0);
        let at = |roster: &PartyRoster, players: &OthersTracker, generation| aim_ally_position(roster, players, 42, generation);
        assert!(view(&roster, None).unwrap().aim_ally(42));
        assert_eq!(at(&roster, &players, 1), Some(point));
        assert_eq!(at(&roster, &players, 0), None);
        roster.apply(&RosterPacket::PartyAssign { player: 42, party: NO_PARTY });
        assert!(!view(&roster, None).unwrap().aim_ally(42));
        assert_eq!(at(&roster, &players, 1), None);
        roster.apply(&RosterPacket::PartyAssign { player: 42, party: 5 });
        roster.apply(&RosterPacket::Relation { from: 42, to: 2, flags: relation::HOSTILE });
        assert!(!view(&roster, None).unwrap().aim_ally(42));
        assert_eq!(at(&roster, &players, 1), None);
        roster.apply(&RosterPacket::Relation { from: 42, to: 2, flags: 0 });

        players.units.get_mut(&42).unwrap().life = OtherLife::Dead;
        assert_eq!(at(&roster, &players, 1), None);
        players.observe(&assigned, Some(2), true, &|_| None, 1);
        assert_eq!(at(&roster, &players, 1), None);
        assert_eq!(at(&roster, &players, 2), Some(point));
        roster.apply(&RosterPacket::Left { player: 42 });
        assert_eq!(at(&roster, &players, 2), None);
    }

    #[test]
    fn party_views_publish_tracks_0x7f_area_updates_and_clears_on_leave() {
        use d2_gs::d2gs::WorldEvent;
        use d2_gs::hirelings::PetPacket;
        let mut world = ClientWorld::new("Local");
        world.player_id = Some(1);
        world.party.set_local(1);
        world.apply(&WorldEvent::Roster(join(1, 3, "Local", 99, 1)));
        world.apply(&WorldEvent::Roster(join(2, 1, "PeerSorc", 85, 1)));
        let mut views = PartyViews::default();
        let v0 = views.publish(&world).expect("initial view");
        assert_eq!(v0.members[0].area, None);
        world.apply(&WorldEvent::Pet(PetPacket::UnitLife { is_player: true, percent: 100, unit: 2, level: 2 }));
        let v1 = views.publish(&world).expect("updated view on 0x7F area");
        assert!(!Arc::ptr_eq(&v0, &v1));
        assert_eq!(v1.members[0].area, Some(2));
        world.apply(&WorldEvent::Roster(RosterPacket::Left { player: 2 }));
        let v2 = views.publish(&world).expect("view after leave");
        assert!(v2.members.is_empty());
        assert_eq!(world.ally_life.level(2), None);
    }

    #[test]
    fn party_view_hides_stale_0x7f_area_after_leaving_shared_party() {
        use d2_gs::d2gs::WorldEvent;
        use d2_gs::hirelings::PetPacket;
        let mut world = ClientWorld::new("Local");
        world.player_id = Some(1);
        world.party.set_local(1);
        world.apply(&WorldEvent::Roster(join(1, 3, "Local", 99, 1)));
        world.apply(&WorldEvent::Roster(join(2, 1, "PeerSorc", 85, 1)));
        world.apply(&WorldEvent::Pet(PetPacket::UnitLife { is_player: true, percent: 80, unit: 2, level: 3 }));
        let mut views = PartyViews::default();
        assert_eq!(views.publish(&world).unwrap().members[0].area, Some(3));
        // Peer leaves the party: server stops sending 0x7F for them, so stale area must not linger.
        world.apply(&WorldEvent::Roster(RosterPacket::PartyAssign { player: 2, party: NO_PARTY }));
        assert_eq!(views.publish(&world).unwrap().members[0].area, None);
    }

    fn join_frame(player: u32, class: u8, name: &str, level: u16, party: u16) -> Vec<u8> {
        let mut p = vec![SRV_PLAYER_JOIN, 0, 0];
        p.extend_from_slice(&player.to_le_bytes());
        p.push(class);
        let mut n = [0u8; 16];
        n[..name.len()].copy_from_slice(name.as_bytes());
        p.extend_from_slice(&n);
        for v in [level, party, 0, 0, 0] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&[0, 0]);
        let len = p.len() as u16;
        p[1..3].copy_from_slice(&len.to_le_bytes());
        p
    }

    fn relation_msg(from: u32, to: u32, flags: u16) -> RosterPacket {
        let mut p = vec![SRV_RELATION];
        p.extend_from_slice(&from.to_le_bytes());
        p.extend_from_slice(&to.to_le_bytes());
        p.extend_from_slice(&flags.to_le_bytes());
        packet(&p)
    }

    fn roster() -> PartyRoster {
        let mut r = PartyRoster::new();
        for p in [join(2, 3, "Paly", 24, NO_PARTY), join(3, 1, "Sorc", 30, 4), join(1, 6, "Me", 10, NO_PARTY)] {
            r.apply(&p);
        }
        r
    }

    #[test]
    fn no_view_before_the_local_player_is_known() {
        assert_eq!(view(&roster(), None), None);
    }

    #[test]
    fn the_view_lists_the_other_players_with_their_published_relations() {
        let mut r = roster();
        r.set_local(1);
        let v = view(&r, None).unwrap();
        assert_eq!((v.local, v.local_party, v.hardcore), (1, None, None));
        assert_eq!(v.members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Paly", "Sorc"]);
        let paly = &v.members[0];
        assert_eq!((paly.class, paly.level, paly.party, paly.state, paly.flags, paly.flags_to_you), (3, 24, None, None, None, None));
        assert_eq!((paly.loot(), paly.squelch(), paly.hostile(), paly.hostile_to_you()), (None, None, None, None));
        assert_eq!(v.members[1].party, Some(4));
        // Relations and party state, in both directions.
        r.apply(&relation_msg(1, 2, relation::SQUELCH | relation::HOSTILE));
        r.apply(&relation_msg(2, 1, relation::HOSTILE));
        r.apply(&packet(&[SRV_PARTY_STATE, 3, 0, 0, 0, 2]));
        r.apply(&packet(&[SRV_PARTY_ASSIGN, 1, 0, 0, 0, 4, 0]));
        let v = view(&r, None).unwrap();
        let paly = &v.members[0];
        assert_eq!((paly.loot(), paly.squelch(), paly.hostile(), paly.hostile_to_you()), (Some(false), Some(true), Some(true), Some(true)));
        assert_eq!(v.members[1].state, Some(PartyState::InvitedBy));
        assert_eq!(v.local_party, Some(4), "0x8D for the local player");
    }

    /// The local player is published by several messages: its own 0x5B (before or after the 0x59 assignment, and
    /// again on a rejoin), a 0x75 / 0x8D for itself. It is never listed and never listed twice.
    #[test]
    fn the_local_player_is_deduplicated_and_never_listed() {
        let mut r = PartyRoster::new();
        r.apply(&join(1, 6, "Me", 10, NO_PARTY));
        r.apply(&join(2, 3, "Paly", 24, NO_PARTY));
        r.set_local(1);
        r.apply(&join(1, 6, "Me", 11, 7));
        r.apply(&join(2, 3, "Paly", 24, 7));
        let mut own = vec![d2_gs::party_roster::SRV_ROSTER_UPDATE];
        own.extend_from_slice(&1u32.to_le_bytes());
        for v in [7u16, 11, 0, 1] {
            own.extend_from_slice(&v.to_le_bytes());
        }
        r.apply(&packet(&own));
        r.apply(&packet(&[SRV_PARTY_ASSIGN, 1, 0, 0, 0, 7, 0]));
        assert_eq!(r.members().iter().filter(|m| m.player == 1).count(), 1, "one roster entry for the local player");
        assert_eq!(r.members().len(), 2);
        let v = view(&r, None).unwrap();
        assert_eq!(v.members.iter().map(|m| m.player).collect::<Vec<_>>(), [2]);
        assert_eq!(v.local_party, Some(7));
        // The panel's AUTHORED offline roster lists only other players too.
        let sample = offline_sample();
        assert!(sample.members.iter().all(|m| m.player != sample.local));
    }

    fn apply_frame(world: &mut ClientWorld, bytes: &[u8]) {
        let (event, consumed) = d2_gs::d2gs::decode_world(bytes).unwrap().unwrap();
        assert_eq!(consumed, bytes.len());
        world.apply(&event);
    }

    fn assign_player_frame(player: u32, name: &str) -> [u8; 26] {
        let mut frame = [0; 26];
        frame[0] = 0x59;
        frame[1..5].copy_from_slice(&player.to_le_bytes());
        frame[5] = 3;
        frame[6..6 + name.len()].copy_from_slice(name.as_bytes());
        frame[22..26].copy_from_slice(&[40, 0, 50, 0]);
        frame
    }

    #[test]
    fn party_leave_eligibility_follows_the_local_server_roster() {
        use d2_gs::party_roster::{PartyRefusal, PartyRequests};

        let mut world = ClientWorld::new("Me");
        let mut views = PartyViews::default();
        let mut requests = PartyRequests::new();
        let local = 0x0102_0304;

        // Another player's join and assignment say nothing about our identity.
        apply_frame(&mut world, &join_frame(2, 3, "Paly", 24, 4));
        apply_frame(&mut world, &assign_player_frame(2, "Paly"));
        assert!(views.publish(&world).is_none());
        assert_eq!(requests.request_leave(&world.party), Err(PartyRefusal::NoLocalPlayer));

        apply_frame(&mut world, &assign_player_frame(local, "mE"));
        assert_eq!(views.publish(&world).unwrap().local, local);
        assert_eq!(requests.request_leave(&world.party), Err(PartyRefusal::NotInRoster));
        apply_frame(&mut world, &join_frame(local, 3, "Me", 10, NO_PARTY));
        assert_eq!(views.publish(&world).unwrap().local_party, None);
        assert_eq!(requests.request_leave(&world.party), Err(PartyRefusal::NoSharedParty));

        apply_frame(&mut world, &[SRV_PARTY_ASSIGN, 4, 3, 2, 1, 7, 0]);
        assert_eq!(views.publish(&world).unwrap().local_party, Some(7));
        assert_eq!(requests.request_leave(&world.party), Err(PartyRefusal::NoSharedParty));
        apply_frame(&mut world, &[SRV_PARTY_ASSIGN, 2, 0, 0, 0, 7, 0]);
        let joined = views.publish(&world).unwrap();
        assert_eq!(joined.members.len(), 1);
        assert_eq!((joined.members[0].player, joined.members[0].party), (2, Some(7)));
        let sent = requests.request_leave(&world.party).unwrap();
        assert_eq!(sent.encode(), [0x5E, 9, 4, 3, 2, 1]);
        assert!(Arc::ptr_eq(&joined, &views.publish(&world).unwrap()));

        apply_frame(&mut world, &[SRV_PARTY_ASSIGN, 2, 0, 0, 0, 0xFF, 0xFF]);
        assert_eq!(requests.pending(&world.party), Some(sent));
        assert_eq!(views.publish(&world).unwrap().local_party, Some(7));
        apply_frame(&mut world, &[SRV_PARTY_ASSIGN, 4, 3, 2, 1, 0xFF, 0xFF]);
        assert_eq!(requests.pending(&world.party), None);
        assert_eq!(views.publish(&world).unwrap().local_party, None);
        assert_eq!(requests.request_leave(&world.party), Err(PartyRefusal::NoSharedParty));

        // Eligibility opens again only after both server memberships are known.
        apply_frame(&mut world, &[SRV_PARTY_ASSIGN, 2, 0, 0, 0, 7, 0]);
        assert_eq!(requests.request_leave(&world.party), Err(PartyRefusal::NoSharedParty));
        apply_frame(&mut world, &[SRV_PARTY_ASSIGN, 4, 3, 2, 1, 7, 0]);
        assert_eq!(requests.request_leave(&world.party), Ok(sent));
    }

    #[test]
    fn softcore_refuses_directed_loot_changes_from_both_party_rows() {
        use d2_gs::d2gs::GameFlags;
        use d2_gs::party_roster::{GAME_FLAG_HARDCORE, PartyLootRefusal, PartyLootRequests};

        let game = |flags| GameFlags { difficulty: 0, flags, expansion: true, ladder: false };
        let softcore = game(0);
        let hardcore = game(GAME_FLAG_HARDCORE);
        // Deliberately asymmetric input exercises revocation even if a softcore
        // server never publishes an enabled loot bit. No request goes on the wire.
        for (local, peer, outgoing, incoming, allow) in [
            (1, 2, relation::LOOT, 0, false),
            (2, 1, 0, relation::LOOT, true),
        ] {
            let mut roster = PartyRoster::new();
            roster.set_local(local);
            roster.apply(&join(1, 1, "Alpha", 1, 5));
            roster.apply(&join(2, 3, "Beta", 1, 5));
            roster.apply(&relation_msg(1, 2, relation::LOOT));
            roster.apply(&relation_msg(2, 1, 0));
            let mut views = PartyViews::for_game(&softcore);
            let before = views.publish_roster(&roster).unwrap();
            assert_eq!((before.local, before.local_party, before.hardcore), (local, Some(5), Some(false)));
            assert_eq!(before.members.len(), 1);
            let row = &before.members[0];
            assert_eq!((row.player, row.party), (peer, Some(5)));
            assert_eq!((row.flags, row.flags_to_you), (Some(outgoing), Some(incoming)));
            assert_eq!(row.loot(), Some(!allow));

            let mut requests = PartyLootRequests::default();
            for _ in 0..2 {
                assert_eq!(
                    requests.request(&roster, &softcore, row.player, allow),
                    Err(PartyLootRefusal::NotHardcore),
                );
            }
            assert_eq!(roster.flags(local, peer), Some(outgoing));
            assert_eq!(roster.flags(peer, local), Some(incoming));
            assert_eq!(views.publish_roster(&roster).unwrap(), before);

            // The identical change must still be actionable with the game gate open.
            let command = requests.request(&roster, &hardcore, row.player, allow).unwrap();
            assert_eq!(command.encode(), [0x5D, 1, u8::from(allow), peer as u8, 0, 0, 0]);
        }
    }

    #[test]
    fn party_loot_eligibility_follows_hardcore_and_the_outgoing_server_relation() {
        use d2_gs::d2gs::GameFlags;
        use d2_gs::party_roster::{GAME_FLAG_HARDCORE, PartyLootRefusal, PartyLootRequests, SRV_ROSTER_UPDATE};

        let game = |flags| GameFlags { difficulty: 0, flags, expansion: true, ladder: false };
        let hardcore = game(GAME_FLAG_HARDCORE);
        let softcore = game(0);
        let mut world = ClientWorld::new("Me");
        let mut views = PartyViews::for_game(&hardcore);
        let mut requests = PartyLootRequests::default();
        let mut publish = |world: &ClientWorld| views.publish(world).unwrap();

        apply_frame(&mut world, &assign_player_frame(1, "Me"));
        apply_frame(&mut world, &join_frame(1, 3, "Me", 10, NO_PARTY));
        apply_frame(&mut world, &join_frame(2, 3, "Paly", 24, NO_PARTY));
        apply_frame(&mut world, &[SRV_RELATION, 2, 0, 0, 0, 1, 0, 0, 0, 1, 0]);
        let view = publish(&world);
        assert_eq!((view.hardcore, view.local_party, view.members[0].loot()), (Some(true), None, None));
        assert_eq!(requests.request(&world.party, &hardcore, 2, true), Err(PartyLootRefusal::UnknownFlags));

        apply_frame(&mut world, &[SRV_ROSTER_UPDATE, 2, 0, 0, 0, 0xFF, 0xFF, 24, 0, 0, 0, 0, 0]);
        assert_eq!(publish(&world).members[0].loot(), Some(false));
        assert_eq!(requests.request(&world.party, &softcore, 2, true), Err(PartyLootRefusal::NotHardcore));
        assert_eq!(requests.request(&world.party, &hardcore, 2, true).unwrap().encode(), [0x5D, 1, 1, 2, 0, 0, 0]);
        assert_eq!(publish(&world).members[0].loot(), Some(false));
        assert_eq!(requests.request(&world.party, &hardcore, 2, true), Err(PartyLootRefusal::Pending));

        apply_frame(&mut world, &[SRV_RELATION, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0]);
        assert_eq!(publish(&world).members[0].loot(), Some(true));
        assert_eq!(requests.request(&world.party, &hardcore, 2, true), Err(PartyLootRefusal::Unchanged));
        assert_eq!(requests.request(&world.party, &hardcore, 2, false).unwrap().encode(), [0x5D, 1, 0, 2, 0, 0, 0]);
        assert_eq!(publish(&world).members[0].loot(), Some(true));
        apply_frame(&mut world, &[SRV_ROSTER_UPDATE, 2, 0, 0, 0, 0xFF, 0xFF, 24, 0, 0, 0, 0, 0]);
        assert_eq!(publish(&world).members[0].loot(), Some(false));

        apply_frame(&mut world, &[SRV_PLAYER_LEFT, 2, 0, 0, 0]);
        assert!(publish(&world).members.is_empty());
        assert_eq!(requests.request(&world.party, &hardcore, 2, true), Err(PartyLootRefusal::InvalidTarget));
    }

    #[test]
    fn the_publisher_follows_the_roster_revision() {
        let mut r = roster();
        r.set_local(1);
        let mut views = PartyViews::default();
        let a = views.publish_roster(&r).unwrap();
        assert!(Arc::ptr_eq(&a, &views.publish_roster(&r).unwrap()), "unchanged roster: same Arc");
        r.apply(&packet(&[SRV_PLAYER_LEFT, 2, 0, 0, 0]));
        let b = views.publish_roster(&r).unwrap();
        assert!(!Arc::ptr_eq(&a, &b));
        assert_eq!(b.members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Sorc"]);
        assert!(views.publish_roster(&PartyRoster::new()).is_none());
    }

    /// AUTHORED 0x01 game flags (no capture): the joined game's bit 0x800 gives `hardcore`; without game flags it
    /// stays unknown.
    #[test]
    fn the_game_flags_give_hardcore_and_without_them_it_stays_unknown() {
        use d2_gs::d2gs::GameFlags;
        let mut r = roster();
        r.set_local(1);
        let game = |flags| GameFlags { difficulty: 0, flags, expansion: true, ladder: false };
        assert_eq!(PartyViews::for_game(&game(0x0010_0800)).publish_roster(&r).unwrap().hardcore, Some(true));
        assert_eq!(PartyViews::for_game(&game(0x0010_0000)).publish_roster(&r).unwrap().hardcore, Some(false));
        assert_eq!(PartyViews::default().publish_roster(&r).unwrap().hardcore, None);
        assert_eq!(offline_sample().hardcore, None);
    }
}
