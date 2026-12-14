//! Recorder only. Search until the first resolved imp seat, then let one timed
//! Report run out the watch. The Rec delay is the passive tail on every exit.
//! Neither a seat change nor a gap in point updates establishes a jump-off.

use super::{Move, MoveScript};
use crate::monsters::{MonsterRegistry, MonsterUnit, PointRule};
use crate::play::movement::LifeState;
use d2_gs::monsters::ServerUnitId;

const SEARCH_MS: u64 = 90_000;
const GAP_MS: u64 = 5_000;
const SUFFIX: usize = 4;

pub(super) fn validate(steps: &[(&str, u64, Move)], arm: usize, watch: &str, cleanup: &str) -> Result<(), String> {
    use Move::*;
    let Some((before, suffix)) = steps.split_last_chunk::<SUFFIX>() else {
        return Err("ArmImpWatch needs a watch and cleanup".into());
    };
    let unique = |label: &str| steps.iter().filter(|s| s.0 == label).count() == 1;
    if arm == 0
        || arm + 1 >= before.len()
        || before[arm].1 != 0
        || before[arm - 1].2 != Rec
        || before[..arm - 1].iter().any(|s| matches!(s.2, Rec | Leave))
        // Dotted travel scenarios can skip a suffix on a retry timeout.
        || steps[arm - 1..].iter().any(|s| s.0.contains('.'))
        || steps.iter().any(|s| s.1 > 150_000)
        || !before[arm + 1..].iter().all(|s| matches!(s.2,
            Walk { .. } | Hunt { kind: "siegebeast", .. } | Shot | Report))
    {
        return Err("ArmImpWatch requires Rec, immediate arm and a Walk/Hunt siegebeast/Shot/Report search".into());
    }
    if !unique(watch)
        || !unique(cleanup)
        || suffix[0].0 != watch
        || suffix[1].0 != cleanup
        || !matches!(suffix, [(_, 1..=150_000, Report), (_, 1..=5_000, Rec), (_, 1..=5_000, Report), (_, 1..=5_000, Leave)])
    {
        return Err("ArmImpWatch requires unique forward labels for the timed Report and Rec, then Report and Leave".into());
    }
    Ok(())
}

#[derive(Debug)]
pub(super) struct Watch {
    armed: u64,
    searched_revision: Option<u64>,
    pair: Option<[Sample; 2]>,
}

#[derive(Debug)]
struct Sample {
    key: (ServerUnitId, u32),
    revision: u64,
    // None until a new current point arrives after the latch.
    received: Option<u64>,
}

impl Sample {
    fn latch(unit: &MonsterUnit) -> Self {
        Self { key: (unit.id, unit.spawn), revision: unit.point.0, received: None }
    }

    fn update(&mut self, units: &MonsterRegistry, start: u64, now: u64) -> Result<Option<(ServerUnitId, u32)>, &'static str> {
        let unit = units.get(self.key.0).ok_or("removed")?;
        if unit.spawn != self.key.1 {
            return Err("reused");
        }
        if !unit.alive() {
            return Err("dead");
        }
        // A late sample cannot repair a gap. A destination, Keep or unrelated
        // registry change cannot refresh this spawn, even at the same cell.
        if now.saturating_sub(self.received.unwrap_or(start)) > GAP_MS {
            return Err("inconclusive-gap");
        }
        let (revision, rule) = unit.point;
        if revision > self.revision && rule != PointRule::Keep {
            self.revision = revision;
            self.received = Some(now);
        }
        Ok(unit.mount)
    }
}

fn first_pair(units: &MonsterRegistry) -> Option<[Sample; 2]> {
    let catalog = units.catalog()?;
    let family = |unit: &MonsterUnit, base: &str| {
        unit.alive()
            && catalog.resolve_wire(u32::from(unit.class.class.0)).ok().and_then(|row| catalog.base(row)).is_some_and(|row| row.id == base)
    };
    units
        .units()
        .filter_map(|rider| {
            let (id, spawn) = rider.mount?;
            let beast = units.get(id)?;
            (spawn == beast.spawn && family(rider, "imp1") && family(beast, "siegebeast1"))
                .then(|| [Sample::latch(rider), Sample::latch(beast)])
        })
        .min_by_key(|pair| pair[0].key)
}

impl MoveScript {
    pub(crate) fn arm_imp_watch(&mut self, now: u64, life: LifeState, units: &MonsterRegistry) {
        self.imp_watch = Some(Watch { armed: now, searched_revision: None, pair: None });
        self.observe_imp(now, life, units);
    }

    /// Called after each applied event (including multiple events in one receive)
    /// and before tick can release a timed step or a retry. Only the script moves.
    pub(crate) fn observe_imp(&mut self, now: u64, life: LifeState, units: &MonsterRegistry) {
        let Some(state) = self.imp_watch.as_mut() else { return };
        let steps = self.stash.as_deref().expect("validated ArmImpWatch route");
        let watch = steps.len() - SUFFIX;
        let cleanup = watch + 1;
        let reserve = steps[cleanup..].iter().map(|s| s.1).sum::<u64>() + 1_000;
        let (subject, outcome) = if life != LifeState::Alive {
            ("hero", "not-alive")
        } else if self.first.zip(self.deadline).is_some_and(|(first, limit)| now.saturating_sub(first) >= limit.saturating_sub(reserve))
        {
            ("script", "deadline-reserve")
        } else if let Some([rider, beast]) = &mut state.pair {
            let seat = rider.update(units, self.step_ms, now);
            let host = beast.update(units, self.step_ms, now);
            match (seat, host) {
                (Err(why), _) => ("rider", why),
                (_, Err(why)) => ("beast", why),
                (Ok(link), _) if link != Some(beast.key) => ("rider", "seat-changed"),
                _ if now.saturating_sub(self.step_ms) >= steps[watch].1 => ("script", "watch-limit"),
                _ => return,
            }
        } else if now.saturating_sub(state.armed) >= SEARCH_MS {
            ("script", "search-limit")
        } else {
            if state.searched_revision.replace(units.revision()) != Some(units.revision())
                && let Some(pair) = first_pair(units)
            {
                eprintln!("imp-watch latch at {now} ms rider {:?} beast {:?}", pair[0], pair[1]);
                state.pair = Some(pair);
                self.redirect_imp(watch, now);
                return;
            }
            if self.at < watch {
                return;
            }
            ("script", "no-pair")
        };
        eprintln!("imp-watch end at {now} ms {subject} {outcome} hero {life:?} pair {:?}", state.pair);
        self.imp_watch = None;
        // At the watch limit the scheduled Report is already due. Other exits
        // skip it and start the same short recording tail immediately.
        if outcome != "watch-limit" {
            self.redirect_imp(cleanup, now);
        }
    }

    fn redirect_imp(&mut self, at: usize, now: u64) {
        self.at = at;
        self.step_ms = now;
        self.retry = None;
        self.approach = None;
        self.escape = Default::default();
        self.shot_wait = None;
    }
}

#[cfg(test)]
mod tests;
