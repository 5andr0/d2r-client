//! Character Select combines session observations with an optional saved-act snapshot.
//! Both sources follow the signed-in worker's realm, endpoint, character and class.
use super::super::preview_act::PreviewActs;
use super::{Character, ConfirmedAct, RealmResult, SocketAddr, listed_as, session_lost};
use d2_bnet::session::CharacterAct;

pub(super) struct RosterActs {
    observed: PreviewActs,
    saved: PreviewActs,
    // Observations also seen in a subsequent saved roster. A later change may supersede them.
    matched: PreviewActs,
}

impl RosterActs {
    pub(super) fn new(realm: String, endpoint: SocketAddr) -> Self {
        Self {
            observed: PreviewActs::new(realm.clone(), endpoint),
            saved: PreviewActs::new(realm.clone(), endpoint),
            matched: PreviewActs::new(realm, endpoint),
        }
    }

    pub(super) fn reopen(&mut self, realm: &str, endpoint: SocketAddr) {
        self.observed.reopen(realm, endpoint);
        self.saved.reopen(realm, endpoint);
        self.matched.reopen(realm, endpoint);
    }

    pub(super) fn forget(&mut self, name: &str) {
        self.observed.forget(name);
        self.saved.forget(name);
        self.matched.forget(name);
    }

    pub(super) fn remember(&mut self, name: &str, class: u8, act: ConfirmedAct) {
        self.matched.forget(name);
        self.observed.remember(name, class, act);
    }

    pub(super) fn get(&self, name: &str, class: u8) -> Option<ConfirmedAct> {
        // A post-game roster can race the save. Preserve the server's newer LOADACT.
        self.observed.get(name, class).or_else(|| self.saved.get(name, class))
    }

    pub(super) fn refresh(
        &mut self,
        roster: &[Character],
        rust_gateway: bool,
        request: impl FnOnce() -> RealmResult<Vec<CharacterAct>>,
    ) -> RealmResult<()> {
        let listed = |name: &str, class| roster.iter().any(|entry| listed_as(entry, name, class));
        self.observed.retain(listed);
        self.matched.retain(listed);
        // A missing entry or an unavailable extension must never reuse an older snapshot.
        self.saved.retain(|_, _| false);
        if !rust_gateway {
            return Ok(());
        }
        let rows = match request() {
            Ok(rows) => rows,
            Err(error) if session_lost(&error) => return Err(error),
            Err(error) => {
                eprintln!("realm: optional character acts unavailable: {error}");
                return Ok(());
            }
        };
        // The session validates the wire version and nonce. Bind each name to exactly one
        // character in the final list, independent of order or the spelling used by the gateway.
        for entry in roster {
            let Some(summary) = entry.summary.as_ref() else { continue };
            if entry.name.is_empty() || roster.iter().filter(|c| c.name.eq_ignore_ascii_case(&entry.name)).count() != 1 {
                continue;
            }
            let mut matching = rows.iter().filter(|row| row.name.eq_ignore_ascii_case(&entry.name));
            let Some(index) = matching.next().and_then(|row| row.act) else { continue };
            if matching.next().is_some() || (index == 4 && !summary.expansion()) {
                continue;
            }
            if let Some(act) = ConfirmedAct::from_world_index(index) {
                // A matching read ends the save race for this observation. Do not let it
                // mask a later committed move or a same-name recreation on another session.
                // Keep it as a fallback across missing or timed-out replies.
                if self.observed.get(&entry.name, summary.class) == Some(act) {
                    self.matched.remember(&entry.name, summary.class, act);
                } else if self.matched.get(&entry.name, summary.class).is_some() {
                    self.matched.forget(&entry.name);
                    self.observed.forget(&entry.name);
                }
                self.saved.remember(&entry.name, summary.class, act);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_bnet::session::RealmError;
    use d2_bnet::statstring::{CharacterSummary, FLAG_EXPANSION, FLAG_LADDER};

    const ENDPOINT: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 6112);

    fn hero(name: &str) -> Character {
        Character {
            name: name.into(),
            expiration: 0,
            statstring: Vec::new(),
            summary: Some(CharacterSummary { class: 1, flags: FLAG_EXPANSION | FLAG_LADDER | (10 << 8), act: 1, ..Default::default() }),
        }
    }

    fn saved(name: &str, act: Option<u8>) -> CharacterAct {
        CharacterAct { name: name.into(), act }
    }

    #[test]
    fn legacy_never_requests_acts_or_uses_the_ladder_slot() {
        let mut acts = RosterActs::new("Realm".into(), ENDPOINT);
        let roster = [hero("Ladder")];
        acts.refresh(&roster, false, || panic!("unexpected gateway request")).unwrap();
        assert_eq!(acts.get("Ladder", 1), None);
        let observed = ConfirmedAct::from_world_index(2).unwrap();
        acts.remember("Ladder", 1, observed);
        acts.refresh(&roster, false, || panic!("unexpected gateway request")).unwrap();
        assert_eq!(acts.get("Ladder", 1), Some(observed));
    }

    #[test]
    fn gateway_joins_by_name_and_replaces_the_snapshot() {
        let mut acts = RosterActs::new("Realm".into(), ENDPOINT);
        let roster = [hero("First"), hero("Second"), hero("Unknown")];
        let mut calls = 0;
        acts.refresh(&roster, true, || {
            calls += 1;
            Ok(vec![saved("SECOND", Some(0)), saved("first", Some(4)), saved("Unknown", None), saved("Absent", Some(1))])
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(acts.get("First", 1), ConfirmedAct::from_world_index(4));
        assert_eq!(acts.get("Second", 1), ConfirmedAct::from_world_index(0));
        assert_eq!(acts.get("First", 2), None);
        assert_eq!(acts.get("Unknown", 1), None);
        assert_eq!(acts.get("Absent", 1), None);
        acts.refresh(&roster, true, || Ok(vec![saved("First", None)])).unwrap();
        assert_eq!(acts.get("First", 1), None);
        assert_eq!(acts.get("Second", 1), None);
    }

    #[test]
    fn ambiguous_invalid_and_classic_act_five_are_unknown() {
        let mut acts = RosterActs::new("Realm".into(), ENDPOINT);
        let mut roster = ["Classic", "Broken", "Bad", "Dup", "Twice", "TWICE", "Good"].map(hero);
        roster[0].summary.as_mut().unwrap().flags = 0;
        roster[1].summary = None;
        acts.refresh(&roster, true, || {
            Ok(vec![
                saved("Classic", Some(4)),
                saved("Broken", Some(2)),
                saved("Bad", Some(5)),
                saved("Dup", Some(3)),
                saved("dup", Some(2)),
                saved("Twice", Some(3)),
                saved("Good", Some(3)),
            ])
        })
        .unwrap();
        for entry in &roster[..6] {
            assert_eq!(acts.get(&entry.name, 1), None, "{}", entry.name);
        }
        assert_eq!(acts.get("Good", 1), ConfirmedAct::from_world_index(3));
    }

    #[test]
    fn game_observation_wins_over_a_lagging_save_and_both_follow_identity() {
        let mut acts = RosterActs::new("Realm".into(), ENDPOINT);
        let roster = [hero("Played"), hero("Other")];
        let read = || Ok(vec![saved("Played", Some(1)), saved("Other", Some(3))]);
        let observed = ConfirmedAct::from_world_index(4).unwrap();
        acts.remember("Played", 1, observed);
        acts.reopen("Realm", ENDPOINT);
        acts.refresh(&roster, true, read).unwrap();
        assert_eq!(acts.get("played", 1), Some(observed));
        acts.forget("PLAYED");
        assert_eq!(acts.get("Played", 1), None);
        assert_eq!(acts.get("Other", 1), ConfirmedAct::from_world_index(3));
        acts.remember("Played", 1, observed);
        acts.reopen("Realm", SocketAddr::new(ENDPOINT.ip(), 6113));
        assert_eq!(acts.get("Played", 1), None);
        assert_eq!(acts.get("Other", 1), None);
        acts.remember("Played", 1, observed);
        acts.refresh(&[], true, || Ok(Vec::new())).unwrap();
        assert_eq!(acts.get("Played", 1), None);
    }

    #[test]
    fn a_confirmed_save_can_be_superseded_by_a_same_name_starter() {
        let mut acts = RosterActs::new("Realm".into(), ENDPOINT);
        let roster = [hero("Played")];
        let last = ConfirmedAct::from_world_index(4).unwrap();
        acts.remember("Played", 1, last);
        acts.refresh(&roster, true, || Ok(vec![saved("Played", Some(4))])).unwrap();
        acts.refresh(&roster, true, || Err(RealmError::Timeout { step: "character acts" })).unwrap();
        assert_eq!(acts.get("Played", 1), Some(last));
        // Another signed-in peer deleted and recreated this name and class between lists.
        acts.reopen("Realm", ENDPOINT);
        let mut starter = hero("Played");
        starter.summary.as_mut().unwrap().flags = FLAG_EXPANSION | FLAG_LADDER;
        acts.refresh(&[starter], true, || Ok(vec![saved("PLAYED", Some(0))])).unwrap();
        assert_eq!(acts.get("Played", 1), ConfirmedAct::from_world_index(0));
        acts.refresh(&roster, true, || Ok(vec![])).unwrap();
        assert_eq!(acts.get("Played", 1), None);
    }

    #[test]
    fn each_game_gets_its_own_save_race_and_another_peer_can_move_after_it() {
        let mut acts = RosterActs::new("Realm".into(), ENDPOINT);
        let roster = [hero("Played")];
        let read = |acts: &mut RosterActs, index| {
            acts.refresh(&roster, true, || Ok(vec![saved("Played", Some(index))])).unwrap();
        };
        acts.remember("Played", 1, ConfirmedAct::from_world_index(1).unwrap());
        read(&mut acts, 1);
        acts.remember("played", 1, ConfirmedAct::from_world_index(3).unwrap());
        read(&mut acts, 1);
        assert_eq!(acts.get("Played", 1), ConfirmedAct::from_world_index(3));
        read(&mut acts, 3);
        read(&mut acts, 2);
        assert_eq!(acts.get("Played", 1), ConfirmedAct::from_world_index(2));
    }

    #[test]
    fn optional_timeout_clears_only_saved_acts_and_connection_loss_propagates() {
        let mut acts = RosterActs::new("Realm".into(), ENDPOINT);
        let roster = [hero("Played"), hero("Saved")];
        let observed = ConfirmedAct::from_world_index(3).unwrap();
        acts.remember("Played", 1, observed);
        acts.refresh(&roster, true, || Ok(vec![saved("Saved", Some(2))])).unwrap();
        assert!(acts.get("Saved", 1).is_some());
        acts.refresh(&roster, true, || Err(RealmError::Timeout { step: "character acts" })).unwrap();
        assert_eq!(acts.get("Saved", 1), None);
        assert_eq!(acts.get("Played", 1), Some(observed));
        assert!(matches!(acts.refresh(&roster, true, || Err(RealmError::Closed)), Err(RealmError::Closed)));
    }
}
