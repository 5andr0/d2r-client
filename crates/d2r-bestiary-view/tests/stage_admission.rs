//! The copied viewer is excluded from lib tests. Exercise its production admission
//! and cache transitions with small resource tokens and no device or installed files.
#[path = "../src/bestiary_stage_admission.rs"]
mod admission;
#[path = "../src/bestiary_stage_warm.rs"]
#[expect(dead_code, reason = "Only the residency loop uses the SAMPLE interval")]
mod admission_warm;

use admission::{Admission, Foreground, Needs, World, channel, promote, retire_incomplete};
use admission_warm::Budget;
use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::Duration;

const READY: World = World {
    alpha: true,
    raw24: true,
    stride20: true,
    casters: true,
    refused: [false; 2],
};
const ONLY20: World = World {
    raw24: false,
    casters: false,
    ..READY
};
const ONLY24: World = World {
    stride20: false,
    ..READY
};

fn mixed() -> Option<Needs> {
    Needs::from_packet(true, 66, Some(40))
}

#[test]
fn admission_upgrade_requires_each_budget_margin_even_without_trim_pressure() {
    const GIB: u64 = 1 << 30;
    // At an 8 GiB limit, exactly 2 GiB covers the reserve and one incoming stage.
    let exact = Budget {
        limit: 8 * GIB,
        usage: 6 * GIB,
        room_cap: 2 * GIB,
        commit_free: 4 * GIB,
        ram_free: 3 * GIB / 2,
    };
    assert!(exact.admits());
    for short in [
        Budget {
            usage: exact.usage + 1,
            ..exact
        },
        Budget {
            room_cap: exact.room_cap - 1,
            ..exact
        },
        Budget {
            commit_free: exact.commit_free - 1,
            ..exact
        },
        Budget {
            ram_free: exact.ram_free - 1,
            ..exact
        },
    ] {
        assert!(!short.admits(), "{short:?}");
        assert!(!short.trim_speculative(), "{short:?}");
    }
}

#[test]
fn admission_foreground_and_promotion_follow_missing_partial_ready() {
    for selected in [None, Some(2), Some(3)] {
        let (mut feed, worker) = channel(World::default(), "missing");
        feed.update(ONLY20, || "stride20");
        let mut feed = if let Some(act) = selected {
            let mut warm = Some((act, feed));
            let (_, promoted) = promote(&mut warm, selected).unwrap();
            assert!(warm.is_none());
            promoted
        } else {
            feed
        };
        // The same shared object acquires raw24 and then its casters.
        feed.update(
            World {
                casters: false,
                ..READY
            },
            || "no casters",
        );
        feed.update(READY, || "complete");
        let (outcome, token) = worker.admit(mixed(), admission::MAX_WAIT).unwrap();
        assert!(matches!(outcome, Admission::Ready));
        assert_eq!(token, "complete");
    }
}

#[test]
fn admission_packet_kinds_and_alpha_must_be_complete() {
    for partial in [
        ONLY20,
        ONLY24,
        World { alpha: false, ..READY },
        World {
            casters: false,
            ..READY
        },
    ] {
        let (mut feed, worker) = channel(partial, 1);
        feed.update(READY, || 2);
        let (outcome, token) = worker.admit(mixed(), Duration::from_secs(1)).unwrap();
        assert!(matches!(outcome, Admission::Ready));
        assert_eq!(token, 2);
    }
    // A stride-20 marker at the end denotes zero draws, even if the world refused that kind.
    for first in [None, Some(66)] {
        let (_, worker) = channel(
            World {
                refused: [false, true],
                ..ONLY24
            },
            (),
        );
        let needs = Needs::from_packet(true, 66, first);
        assert!(matches!(
            worker.admit(needs, Duration::ZERO),
            Ok((Admission::Ready, ()))
        ));
    }
}

#[test]
fn admission_colour_only_waits_for_the_packet_kinds_without_shadow_inputs() {
    let colour = World {
        alpha: false,
        casters: false,
        ..READY
    };
    for partial in [ONLY20, ONLY24] {
        let (mut feed, worker) = channel(World::default(), "missing");
        feed.update(partial, || "partial");
        feed.update(colour, || "colour");
        let needs = Needs::from_packet(false, 8, Some(5));
        assert!(matches!(
            worker.admit(needs, admission::MAX_WAIT),
            Ok((Admission::FoliageReady, "colour"))
        ));
    }

    // Unused pipelines can be absent or permanently refused.
    for (first, raw24) in [(Some(0), false), (Some(8), true), (None, true)] {
        let world = World {
            raw24,
            stride20: !raw24,
            refused: [!raw24, raw24],
            ..colour
        };
        let (_, worker) = channel(world, ());
        assert!(matches!(
            worker.admit(Needs::from_packet(false, 8, first), Duration::ZERO),
            Ok((Admission::FoliageReady, ()))
        ));
    }
    let (_, worker) = channel(ONLY20, ());
    assert!(matches!(
        worker.admit(Needs::from_packet(true, 8, Some(0)), Duration::ZERO),
        Ok((Admission::TimedOut(..), ()))
    ));
}

#[test]
fn admission_colour_timeout_recovers_live_and_retained_scenes_only_when_ready() {
    let needs = Needs::from_packet(false, 8, Some(5));
    let (_, worker) = channel(ONLY20, ());
    let (timeout, ()) = worker.admit(needs, Duration::ZERO).unwrap();
    assert!(matches!(timeout, Admission::TimedOut(_, ONLY20)));
    let mut retained = BTreeMap::from([
        (1, timeout),
        (2, Admission::Ready),
        (3, Admission::FoliageReady),
        (4, timeout),
        (5, timeout),
    ]);
    let slot = Foreground::<()>::Idle;
    let refused = World {
        refused: [true, false],
        ..READY
    };
    for world in [ONLY20, ONLY24, refused] {
        assert!(!slot.needs_replacement(timeout, || world));
        assert!(retire_incomplete(&mut retained, |s| *s, || world).is_empty());
    }
    let colour = World {
        casters: false,
        alpha: false,
        ..READY
    };
    assert!(slot.needs_replacement(timeout, || colour));
    assert_eq!(retire_incomplete(&mut retained, |s| *s, || colour).len(), 3);
    assert_eq!(retained.keys().copied().collect::<Vec<_>>(), [2, 3]);
    assert!(retire_incomplete(&mut retained, |s| *s, || colour).is_empty());
}

#[test]
fn admission_disabled_refused_or_cancelled_never_wait_for_missing_input() {
    for needs in [
        Needs::from_packet(false, 0, Some(0)),
        Needs::from_packet(true, 0, None),
    ] {
        let (_, worker) = channel(World::default(), ());
        assert!(matches!(
            worker.admit(needs, Duration::ZERO),
            Ok((Admission::Disabled, ()))
        ));
    }
    for needs in [mixed(), Needs::from_packet(false, 8, Some(5))] {
        for refused in [[true, false], [false, true]] {
            let (mut feed, worker) = channel(World::default(), ());
            feed.update(World { refused, ..READY }, || ());
            assert!(matches!(
                worker.admit(needs, Duration::from_secs(1)),
                Ok((Admission::Refused, ()))
            ));
        }
    }
    for next in [None, Some(3)] {
        let (feed, worker) = channel(ONLY20, ());
        let mut warm = Some((2, feed));
        assert!(promote(&mut warm, next).is_none());
        assert!(warm.is_none());
        assert!(worker.admit(mixed(), Duration::from_secs(1)).is_err());
    }
}

#[test]
fn admission_promoted_result_that_expired_before_selection_is_rechecked() {
    let (feed, worker) = channel(World::default(), "ordinary scene");
    let (outcome, token) = worker.admit(mixed(), Duration::ZERO).unwrap();
    assert!(matches!(outcome, Admission::TimedOut(_, last) if last == World::default()));
    let mut warm = Some((3, (feed, outcome, token)));
    let (_, (mut selected, outcome, token)) = promote(&mut warm, Some(3)).unwrap();
    // The worker has already sent its result. A ready update alone cannot repair it.
    selected.update(READY, || "fresh resources");
    let (tx, rx) = mpsc::channel();
    tx.send(Ok((outcome, token))).unwrap();
    let mut foreground = Foreground::Loading(rx);
    let mut live = None;
    assert!(
        foreground
            .poll(&mut live, |rx| rx.try_recv(), |_, _| unreachable!())
            .is_none()
    );
    let scene = live.unwrap();
    assert_eq!(scene.1, "ordinary scene");
    assert!(foreground.needs_replacement(scene.0, || READY));
}

#[test]
fn admission_timeout_rechecks_live_promoted_and_retained_once_without_spinning() {
    let (mut feed, worker) = channel(ONLY20, ());
    for _ in 0..10_000 {
        feed.update(ONLY20, || panic!("unchanged frame enqueued another snapshot"));
    }
    let (fallback, ()) = worker.admit(mixed(), Duration::ZERO).unwrap();
    assert!(matches!(fallback, Admission::TimedOut(_, ONLY20)));
    let mut retained = BTreeMap::from([(2, fallback), (3, fallback)]);
    let foreground = Foreground::<()>::Idle;
    for world in [
        World::default(),
        ONLY20,
        ONLY24,
        World {
            casters: false,
            ..READY
        },
    ] {
        assert!(retire_incomplete(&mut retained, |s| *s, || world).is_empty());
        assert!(!foreground.needs_replacement(fallback, || world));
    }
    // A cache hit or an already completed promoted job enters live before the frame check.
    let live = retained.remove(&2).unwrap();
    assert!(foreground.needs_replacement(live, || READY));
    assert_eq!(retire_incomplete(&mut retained, |s| *s, || READY).len(), 1);
    assert!(retire_incomplete(&mut retained, |s| *s, || READY).is_empty());
    for outcome in [Admission::Ready, Admission::Refused, Admission::Disabled] {
        retained.insert(3, outcome);
        for _ in 0..100 {
            assert!(!foreground.needs_replacement(outcome, || READY));
            assert!(retire_incomplete(&mut retained, |s| *s, || READY).is_empty());
        }
        assert!(retained.contains_key(&3));
    }
}

struct Scene {
    act: u8,
    admission: Admission,
    shadows: bool,
}

fn fallback(act: u8) -> Scene {
    Scene {
        act,
        admission: Admission::TimedOut(mixed().unwrap(), ONLY20),
        shadows: false,
    }
}

fn complete(act: u8) -> Scene {
    Scene {
        act,
        admission: Admission::Ready,
        shadows: true,
    }
}

type Slot = Foreground<mpsc::Receiver<Result<Scene, String>>>;

fn poll(slot: &mut Slot, live: &mut Option<Box<Scene>>, selected: Option<u8>) -> Option<Box<Scene>> {
    slot.poll(
        live,
        |rx| rx.try_recv(),
        |old, new| new.admission.replaces(selected, old.act, new.act, new.shadows),
    )
}

#[test]
fn admission_one_replacement_keeps_selected_until_success() {
    for act in [2, 3] {
        let mut live = Some(Box::new(fallback(act)));
        let mut slot = Slot::Idle;
        let mut send = None;
        let mut starts = 0;
        for _ in 0..100 {
            assert!(poll(&mut slot, &mut live, Some(act)).is_none());
            let current = live.as_ref().unwrap();
            assert_eq!(current.act, act);
            assert!(!current.shadows);
            if slot.needs_replacement(current.admission, || READY) {
                starts += 1;
                let (tx, rx) = mpsc::channel();
                send = Some(tx);
                slot = Slot::started(Ok(rx));
            }
            assert!(slot.status(live.is_some()).is_none());
        }
        assert_eq!(starts, 1);
        send.unwrap().send(Ok(complete(act))).unwrap();
        let retired = poll(&mut slot, &mut live, Some(act)).unwrap();
        assert!(!retired.shadows);
        let current = live.unwrap();
        assert_eq!(current.act, act);
        assert!(current.shadows);
        assert!(!slot.needs_replacement(current.admission, || READY));
    }
}

#[test]
fn admission_rejected_replacement_keeps_original_and_stops() {
    for candidate in [
        fallback(2),
        Scene {
            admission: Admission::Disabled,
            ..complete(2)
        },
        Scene {
            admission: Admission::Refused,
            ..complete(2)
        },
        Scene {
            shadows: false,
            ..complete(2)
        },
        complete(3),
    ] {
        let mut live = Some(Box::new(fallback(2)));
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(candidate)).unwrap();
        let mut slot = Slot::Loading(rx);
        assert!(poll(&mut slot, &mut live, Some(2)).is_some());
        assert!(slot.status(live.is_some()).is_none());
        let current = live.unwrap();
        assert_eq!(current.act, 2);
        assert!(matches!(current.admission, Admission::TimedOut(..)));
        assert!(!slot.needs_replacement(current.admission, || READY));
    }
}

#[test]
fn admission_spawn_worker_and_disconnect_errors_only_surface_without_a_scene() {
    for visible in [false, true] {
        let (tx, worker) = mpsc::channel();
        tx.send(Err("worker".into())).unwrap();
        let (gone, disconnected) = mpsc::channel();
        drop(gone);
        for mut slot in [
            Slot::started(Err("spawn".into())),
            Slot::Loading(worker),
            Slot::Loading(disconnected),
        ] {
            let mut live = visible.then(|| Box::new(fallback(2)));
            assert!(poll(&mut slot, &mut live, Some(2)).is_none());
            assert_eq!(live.is_some(), visible);
            assert_eq!(slot.status(live.is_some()).is_none(), visible);
            assert!(matches!(slot, Slot::Failed(_)));
            assert!(!slot.needs_replacement(fallback(2).admission, || READY));
        }
    }
}

#[test]
fn admission_navigation_drops_queued_result_and_cancels_pending_recovery() {
    for next in [None, Some(3)] {
        let (tx, rx) = mpsc::channel();
        let mut slot = Slot::Loading(rx);
        let mut live = Some(Box::new(fallback(2)));
        assert!(poll(&mut slot, &mut live, Some(2)).is_none());
        tx.send(Ok(complete(2))).unwrap();
        // Navigation resets the slot before polling, even on a later return to II.
        slot = Slot::Idle;
        assert!(tx.send(Ok(complete(2))).is_err());
        live = next.map(|act| Box::new(complete(act)));
        assert!(poll(&mut slot, &mut live, next).is_none());
        assert_eq!(live.as_ref().map(|s| s.act), next);
        assert!(slot.needs_replacement(fallback(2).admission, || READY));
        let (feed, pending) = channel(ONLY20, ());
        drop(Foreground::Loading(feed));
        assert!(pending.admit(mixed(), Duration::from_secs(1)).is_err());
    }
}
