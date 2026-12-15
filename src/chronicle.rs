//! Session-scoped Chronicle projection. Only the server's player masks drive cosmetics.
#[cfg(test)]
mod bytes_regression;
#[cfg(test)]
pub(crate) mod preferences;
#[cfg(not(test))]
mod preferences;
#[cfg(test)]
pub(crate) use preferences::with_synthetic_preferences;

use crate::{play::shared_session, presentation::ChronicleView};
use d2_gs::{d2gs::Session, stash::Action};
use d2_save::stash::{ChronicleEntry, ChronicleKind};
use d2r_ui::chronicle::{
    catalog,
    model::{Found, Key, Kind, Progress},
};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, OnceLock},
};

const KINDS: [Kind; 3] = [Kind::Unique, Kind::Set, Kind::Runeword];
const BITS: [u8; 3] = [2, 1, 4];
const STATES: [u32; 3] = [218, 219, 220];

#[derive(Clone, Copy)]
struct Change {
    kind: Kind,
    enabled: bool,
    user: bool,
}

#[derive(Default)]
pub(crate) struct Cache {
    local: Option<u32>,
    masks: HashMap<u32, u8>,
    change: Option<(u32, Change)>,
    deferred_mask: Option<(u32, u8)>,
    desired: Option<[bool; 3]>,
    attempted: [bool; 3],
    bytes: Option<Arc<[u8]>>,
    published: Option<Arc<ChronicleView>>,
    unlocked: Option<[bool; 3]>,
}

fn project(entries: Vec<ChronicleEntry>, source: impl Fn(u16) -> Option<String>) -> Progress {
    let mut progress = Progress::default();
    for row in entries {
        let kind = match row.kind {
            ChronicleKind::Unique => Kind::Unique,
            ChronicleKind::Set => Kind::Set,
            ChronicleKind::Runeword => Kind::Runeword,
        };
        let key = Key { kind, id: row.id };
        progress.found.entry(key).or_insert_with(|| Found {
            minutes: row.minutes,
            source: source(row.source).unwrap_or_default(),
        });
    }
    progress
}

fn eligibility(progress: &Progress) -> [bool; 3] {
    use d2r_ui::assets::{Assets, GameReader};
    // Keep only the installed keys. Unrecognized or duplicate discoveries
    // cannot substitute for missing entries, even if the totals match.
    static KEYS: OnceLock<[Vec<Key>; 3]> = OnceLock::new();
    let keys = KEYS.get_or_init(|| {
        let mut keys: [Vec<Key>; 3] = Default::default();
        match GameReader::new()
            .and_then(|reader| Assets::load(Box::new(reader)))
            .and_then(|assets| catalog::load(&assets))
        {
            Ok(entries) => {
                for entry in entries {
                    keys[entry.key.kind.index()].push(entry.key);
                }
            }
            Err(error) => eprintln!("Chronicle reward catalog unavailable: {error}"),
        }
        keys
    });
    keys.each_ref().map(|required| {
        !required.is_empty() && required.iter().all(|key| progress.found.contains_key(key))
    })
}

impl Cache {
    fn enabled(&self) -> [bool; 3] {
        let mask = self
            .local
            .and_then(|id| self.masks.get(&id))
            .copied()
            .unwrap_or(0);
        BITS.map(|bit| mask & bit != 0)
    }

    pub(crate) fn rewards(&mut self, owner: u32, mask: u8) {
        if let Some((request_owner, change)) = self.change
            && request_owner == owner
        {
            // A previous reward's mask can follow its checkpoint and arrive
            // during the next request. Only that request's bit is pending.
            let bit = BITS[change.kind.index()];
            let previous = self.masks.get(&owner).copied().unwrap_or(0);
            self.masks.insert(owner, (mask & !bit) | (previous & bit));
            self.deferred_mask = Some((owner, mask));
        } else {
            self.masks.insert(owner, mask);
        }
    }

    fn sent(&mut self, change: Change) {
        self.attempted[change.kind.index()] = true;
        self.change = Some((self.local.expect("planned reward has a local owner"), change));
    }

    pub(crate) fn finish(&mut self, accepted: bool) {
        let Some((_, change)) = self.change.take() else {
            return;
        };
        if let Some((owner, mask)) = self.deferred_mask.take() {
            self.masks.insert(owner, mask);
        }
        if accepted && change.user {
            let index = change.kind.index();
            self.desired.get_or_insert_with(read_preferences)[index] = change.enabled;
            #[cfg(test)]
            if preferences::synthetic_active() {
                self.desired = Some(preferences::update(index, change.enabled).unwrap());
            }
            #[cfg(not(test))]
            match preferences::update(index, change.enabled) {
                Ok(merged) => self.desired = Some(merged),
                Err(error) => eprintln!("Chronicle preferences could not be saved: {error}"),
            }
        }
    }

    fn refresh(
        &mut self,
        generation: u64,
        bytes: Arc<[u8]>,
        pending: bool,
        parse: impl FnOnce(&[u8]) -> io::Result<Progress>,
    ) -> Option<Arc<ChronicleView>> {
        let changed = self
            .bytes
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, &bytes) && old != &bytes);
        self.bytes = Some(bytes.clone());
        let enabled = self.enabled();
        let mut progress = if changed {
            self.unlocked = None;
            self.published = None;
            parse(&bytes)
                .inspect_err(|error| eprintln!("Chronicle projection unavailable: {error}"))
                .ok()?
        } else {
            let old = self.published.as_ref()?;
            if old.generation == generation
                && old.pending == pending
                && old.progress.enabled == enabled
            {
                return Some(old.clone());
            }
            old.progress.clone()
        };
        progress.enabled = enabled;
        let view = Arc::new(ChronicleView {
            generation,
            pending,
            progress,
        });
        self.published = Some(view.clone());
        Some(view)
    }

    fn plan(&mut self, view: &ChronicleView, user: Option<(u64, Kind, bool)>) -> Option<Change> {
        if self.local.is_none() || view.pending || self.change.is_some() {
            return None;
        }
        if let Some((generation, kind, enabled)) = user {
            if generation != view.generation || view.progress.enabled[kind.index()] == enabled {
                return None;
            }
            let unlocked = self
                .unlocked
                .get_or_insert_with(|| eligibility(&view.progress));
            return unlocked[kind.index()].then_some(Change {
                kind,
                enabled,
                user: true,
            });
        }
        let desired = *self.desired.get_or_insert_with(read_preferences);
        for kind in KINDS {
            let i = kind.index();
            if desired[i]
                && !self.attempted[i]
                && !view.progress.enabled[i]
                && self
                    .unlocked
                    .get_or_insert_with(|| eligibility(&view.progress))[i]
            {
                return Some(Change {
                    kind,
                    enabled: true,
                    user: false,
                });
            }
        }
        None
    }
}

fn read_preferences() -> [bool; 3] {
    preferences::read()
}

pub(crate) fn set_local_player(player: Option<u32>) {
    shared_session::chronicle(|cache| cache.local = player);
}

pub(crate) fn mask(owner_id: u32) -> u8 {
    shared_session::chronicle(|cache| cache.masks.get(&owner_id).copied().unwrap_or(0)).unwrap_or(0)
}

/// Include explicit zero masks so effect consumers can clear previous rewards.
pub(crate) fn owners() -> Vec<(u32, u8)> {
    shared_session::chronicle(|cache| {
        let mut owners: Vec<_> = cache.masks.iter().map(|(&id, &mask)| (id, mask)).collect();
        owners.sort_unstable_by_key(|&(id, _)| id);
        owners
    })
    .unwrap_or_default()
}

pub(crate) fn enabled() -> [bool; 3] {
    shared_session::chronicle(|cache| cache.enabled()).unwrap_or_default()
}

pub(crate) fn portal_enabled() -> bool {
    enabled()[Kind::Runeword.index()]
}

pub(crate) fn view() -> Option<Arc<ChronicleView>> {
    let (generation, bytes, pending) = shared_session::current()?;
    shared_session::chronicle(|cache| {
        cache.refresh(generation, bytes, pending, |bytes| {
            Ok(project(
                shared_session::chronicle_entries(bytes)?,
                catalog::source_name,
            ))
        })
    })?
}

pub(crate) trait RewardSender {
    fn send_reward(&mut self, generation: u64, action: Action) -> io::Result<bool>;
}

impl RewardSender for Session {
    fn send_reward(&mut self, generation: u64, action: Action) -> io::Result<bool> {
        shared_session::submit(self, generation, action)
    }
}

#[cfg(test)]
pub(crate) fn seed_restore_inputs(desired: [bool; 3], unlocked: [bool; 3]) {
    seed_restore(desired, unlocked, Vec::new());
}

#[cfg(test)]
pub(crate) fn seed_synthetic_view_for_test(unlocked: [bool; 3]) {
    let (generation, bytes, pending) = shared_session::current().unwrap();
    let tables = d2_tables::TxtSaveTables::default();
    shared_session::chronicle(|cache| {
        cache
            .refresh(generation, bytes, pending, |raw| {
                let rows = d2_save::stash::Stash::parse_native(raw, &tables)?.chronicle_entries()?;
                Ok(project(rows, |_| None))
            })
            .unwrap();
        cache.unlocked = Some(unlocked);
    })
    .unwrap();
}

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/_hook_chronicle.rs"));

#[cfg(test)]
fn seed_restore(desired: [bool; 3], unlocked: [bool; 3], rows: Vec<ChronicleEntry>) {
    // This offline fixture uses the native unknown drop source. The injected
    // resolver below deliberately has no installed localization strings.
    assert!(rows.iter().all(|row| {
        matches!(row.kind, ChronicleKind::Unique | ChronicleKind::Set) && row.source == 0x6a5d
    }));
    let (generation, bytes, pending) = shared_session::current().unwrap();
    shared_session::chronicle(|cache| {
        assert!(cache.desired.is_none() && cache.change.is_none());
        assert_eq!(cache.attempted, [false; 3]);
        assert!(cache.deferred_mask.is_none() && cache.published.is_none());
        cache.refresh(generation, bytes, pending, |_| Ok(project(rows, |_| None))).unwrap();
        cache.desired = Some(desired);
        cache.unlocked = Some(unlocked);
    }).unwrap();
}

fn request(session: &mut impl RewardSender, user: Option<(u64, Kind, bool)>) -> io::Result<()> {
    let Some(view) = view() else { return Ok(()) };
    let Some(change) = shared_session::chronicle(|cache| cache.plan(&view, user)).flatten() else {
        return Ok(());
    };
    let state = STATES[change.kind.index()];
    if session.send_reward(
        view.generation,
        Action::Reward {
            state,
            enabled: change.enabled,
        },
    )? {
        shared_session::chronicle(|cache| cache.sent(change));
    }
    Ok(())
}

pub(crate) fn toggle(
    session: &mut Session,
    generation: u64,
    kind: Kind,
    enabled: bool,
) -> io::Result<()> {
    request(session, Some((generation, kind, enabled)))
}

pub(crate) fn restore(session: &mut impl RewardSender) -> io::Result<()> {
    request(session, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_keeps_distinct_kinds_and_first_discovery() {
        let row = |kind, minutes| ChronicleEntry {
            kind,
            id: 70000,
            source: 123,
            minutes,
        };
        let progress = project(
            vec![
                row(ChronicleKind::Set, 17),
                row(ChronicleKind::Unique, 19),
                row(ChronicleKind::Runeword, 20),
                row(ChronicleKind::Set, 22),
            ],
            |id| Some(id.to_string()),
        );
        assert_eq!(progress.found.len(), 3);
        for (kind, minutes) in KINDS.into_iter().zip([19, 17, 20]) {
            let found = &progress.found[&Key { kind, id: 70000 }];
            assert_eq!(found.minutes, minutes);
            assert_eq!(found.source, "123");
        }
    }

    #[test]
    fn projection_reuses_bytes_across_checkpoints_and_caches_errors() {
        let mut cache = Cache::default();
        let first = cache
            .refresh(7, Arc::from([1]), false, |_| Ok(Progress::default()))
            .unwrap();
        let same = cache
            .refresh(7, Arc::from([1]), false, |_| panic!())
            .unwrap();
        assert!(Arc::ptr_eq(&first, &same));
        let next = cache
            .refresh(8, Arc::from([1]), true, |_| panic!())
            .unwrap();
        assert_eq!(next.generation, 8);
        assert!(next.pending);
        assert!(!first.pending);
        assert!(
            cache
                .refresh(9, Arc::from([2]), false, |_| Err(io::Error::other(
                    "bad stash"
                )))
                .is_none()
        );
        assert!(
            cache
                .refresh(10, Arc::from([2]), false, |_| panic!())
                .is_none()
        );
        assert!(
            cache
                .refresh(11, Arc::from([3]), false, |_| Ok(Progress::default()))
                .is_some()
        );
    }

    #[test]
    fn refusal_stops_restore_and_user_toggle_preserves_other_preferences() {
        let mut cache = Cache {
            local: Some(42),
            desired: Some([true, true, false]),
            unlocked: Some([false, true, true]),
            ..Default::default()
        };
        let mut view = ChronicleView {
            generation: 3,
            pending: true,
            progress: Progress::default(),
        };
        assert!(cache.plan(&view, None).is_none());
        view.pending = false;
        assert!(cache.plan(&view, Some((2, Kind::Set, true))).is_none());
        assert!(cache.plan(&view, Some((3, Kind::Unique, true))).is_none());
        let restore = cache.plan(&view, None).unwrap();
        assert_eq!(restore.kind, Kind::Set);
        cache.sent(restore);
        assert!(cache.plan(&view, Some((3, Kind::Runeword, true))).is_none());
        cache.finish(false);
        assert!(cache.plan(&view, None).is_none());
        let click = cache.plan(&view, Some((3, Kind::Runeword, true))).unwrap();
        cache.sent(click);
        cache.finish(false);
        assert_eq!(cache.desired, Some([true, true, false]));
        cache.sent(click);
        cache.finish(true);
        assert_eq!(cache.desired, Some([true, true, true]));
        assert_eq!(cache.enabled(), [false; 3]);
        cache.rewards(42, 4);
        assert_eq!(cache.enabled(), [false, false, true]);
    }

    #[test]
    fn late_mask_publishes_previous_reward_during_next_restore() {
        let mut cache = Cache {
            local: Some(5),
            desired: Some([true, true, false]),
            ..Default::default()
        };
        let bytes: Arc<[u8]> = Arc::from([1]);
        let first = cache.refresh(1, bytes.clone(), false, |_| Ok(Progress::default())).unwrap();
        cache.unlocked = Some([true; 3]);
        let unique = cache.plan(&first, None).unwrap();
        assert_eq!(unique.kind, Kind::Unique);
        cache.sent(unique);
        cache.finish(true);
        let second = cache.refresh(2, bytes.clone(), false, |_| panic!()).unwrap();
        let set = cache.plan(&second, None).unwrap();
        assert_eq!(set.kind, Kind::Set);
        cache.sent(set);
        cache.rewards(5, 2);
        let late = cache.refresh(2, bytes.clone(), true, |_| panic!()).unwrap();
        assert!(late.pending);
        assert_eq!(late.progress.enabled, [true, false, false]);
        cache.rewards(5, 3);
        assert_eq!(cache.enabled(), [true, false, false]);
        cache.finish(true);
        let complete = cache.refresh(3, bytes, false, |_| panic!()).unwrap();
        assert_eq!(complete.progress.enabled, [true, true, false]);
        assert!(cache.plan(&complete, None).is_none());
    }

    #[test]
    fn pending_disable_stays_with_sender_across_assignment_changes() {
        let mut cache = Cache { local: Some(5), desired: Some([true; 3]), ..Default::default() };
        cache.rewards(5, 7);
        cache.sent(Change { kind: Kind::Set, enabled: false, user: true });
        cache.local = None;
        cache.rewards(5, 4);
        assert_eq!(cache.masks[&5], 5);
        cache.local = Some(6);
        cache.rewards(6, 2);
        assert_eq!(cache.enabled(), [true, false, false]);
        cache.finish(true);
        assert_eq!(cache.masks[&5], 4);
        assert_eq!(cache.desired, Some([true, false, true]));
        assert_eq!(cache.enabled(), [true, false, false]);
    }

    #[test]
    fn early_local_mask_waits_for_confirmation_while_other_players_update() {
        let mut cache = Cache {
            local: Some(5),
            ..Default::default()
        };
        cache.rewards(5, 1);
        assert_eq!(cache.enabled(), [false, true, false]);
        cache.sent(Change {
            kind: Kind::Unique,
            enabled: true,
            user: false,
        });
        cache.rewards(5, 3);
        cache.rewards(6, 4);
        assert_eq!(cache.masks[&6], 4);
        assert_eq!(cache.enabled(), [false, true, false]);
        cache.finish(true);
        assert_eq!(cache.enabled(), [true, true, false]);
    }

    #[test]
    fn ineligible_character_and_teardown_clear_portal_and_skip_restore() {
        let mut cache = Cache {
            local: Some(11),
            desired: Some([true; 3]),
            unlocked: Some([false; 3]),
            ..Default::default()
        };
        let view = ChronicleView {
            generation: 1,
            pending: false,
            progress: Progress::default(),
        };
        assert!(cache.plan(&view, None).is_none());
        assert!(cache.plan(&view, Some((1, Kind::Runeword, true))).is_none());
        // A confirmed server mask enables the portal for that owner; clearing the
        // mask or detaching the local player restores default portal state.
        cache.rewards(11, 4);
        assert_eq!(cache.enabled(), [false, false, true]);
        cache.rewards(11, 0);
        assert_eq!(cache.enabled(), [false; 3]);
        cache.rewards(11, 7);
        assert_eq!(cache.enabled(), [true; 3]);
        cache.local = None;
        assert_eq!(cache.enabled(), [false; 3]);
        assert!(cache.plan(&view, None).is_none());
    }
}
