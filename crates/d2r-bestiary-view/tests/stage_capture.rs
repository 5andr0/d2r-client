//! The lib test target omits the render view. Exercise the same admission slot
//! and capture predicate with resource counts instead of device handles.
#[allow(dead_code)]
#[path = "../src/bestiary_stage_admission.rs"]
mod admission;
#[path = "../src/bestiary_stage_capture.rs"]
mod capture;

use admission::{Admission, Foreground, Needs, World};
use capture::{Ambient, Live, Requirements, ready};
use std::sync::mpsc::TryRecvError;

const IDLE: Foreground<()> = Foreground::Idle;
const NONE_REFUSED: [bool; 2] = [false; 2];

fn scene(act: u8, ambient: &Ambient) -> Live<'_> {
    let shadows = matches!(act, 2 | 3);
    Live {
        act,
        admission: if shadows {
            Admission::Ready
        } else {
            Admission::FoliageReady
        },
        required: Requirements {
            shadows,
            cutouts: true,
            foliage: 8,
        },
        shadows,
        cutouts: true,
        foliage: 8,
        ambient,
    }
}

fn check(live: Live<'_>) -> Result<bool, String> {
    ready(Some(live.act), &IDLE, Some(live), NONE_REFUSED)
}

fn timeout(mixed: bool) -> Admission {
    let needs = Needs::from_packet(true, 8, mixed.then_some(4)).unwrap();
    Admission::TimedOut(needs, World::default())
}

#[test]
fn cold_stage_error_is_sticky_until_navigation_then_allows_a_fresh_load() {
    let ambient = Ambient::new(false);
    let mut live: Option<Box<Live<'_>>> = None;
    for (act, fail) in [(2, true), (1, false), (2, false)] {
        // Model the empty foreground on a changed selection. No scene was
        // ever published on the failed visit, so II has no cache hit.
        let mut slot = Foreground::started(Ok(()));
        assert!(live.is_none());
        assert_eq!(ready(Some(act), &slot, None, NONE_REFUSED), Ok(false));
        assert_eq!(slot.status(false).as_deref(), Some("Loading character-select scene..."));
        let reply = if fail {
            Err("initialization stopped".to_string())
        } else {
            Ok(scene(act, &ambient))
        };
        assert!(slot.poll(&mut live, |_| Ok(reply), |_, _| panic!("cold replacement")).is_none());
        if fail {
            // A second frame on this selection cannot consume a success or
            // turn the initialization error back into an empty loading state.
            for _ in 0..2 {
                assert!(live.is_none());
                assert_eq!(slot.status(false).as_deref(), Some("initialization stopped"));
                assert_eq!(
                    ready(Some(act), &slot, None, NONE_REFUSED),
                    Err("Act 2 scene loader: initialization stopped".into())
                );
                assert!(slot.poll(&mut live, |_| panic!("repoll after failure"), |_, _| false).is_none());
            }
        } else {
            assert!(matches!(slot, Foreground::Idle));
            assert_eq!(slot.status(false), None);
            let loaded = *live.take().unwrap();
            assert_eq!(loaded.act, act);
            assert_eq!(ready(Some(act), &slot, Some(loaded), NONE_REFUSED), Ok(true));
        }
    }
}

#[test]
fn stage_capture_only_selected_act_can_gate_capture() {
    let off = Ambient::new(false);
    let failed = Foreground::<()>::Failed("loader stopped".into());
    assert_eq!(ready(None, &failed, None, NONE_REFUSED), Ok(true));
    assert_eq!(
        ready(Some(2), &Foreground::Loading(()), None, NONE_REFUSED),
        Ok(false)
    );
    assert!(
        ready(Some(2), &failed, None, NONE_REFUSED)
            .unwrap_err()
            .contains("loader stopped")
    );
    assert_eq!(
        ready(Some(3), &IDLE, Some(scene(2, &off)), NONE_REFUSED),
        Ok(false)
    );
    for act in 1..=5 {
        assert_eq!(check(scene(act, &off)), Ok(true));
    }
    let mut empty = scene(1, &off);
    empty.admission = Admission::Disabled;
    empty.required.foliage = 0;
    empty.foliage = 0;
    assert_eq!(ready(Some(1), &IDLE, Some(empty), [true; 2]), Ok(true));
}

#[test]
fn stage_capture_waits_for_nonempty_encode_and_preserves_terminal_errors() {
    let mut ambient = Ambient::new(true);
    assert_eq!(check(scene(1, &ambient)), Ok(false));
    assert!(!ambient.record_draw(false));
    assert_eq!(check(scene(1, &ambient)), Ok(false));
    assert!(ambient.record_draw(true));
    assert!(!ambient.record_draw(true));
    assert!(!ambient.record_draw(false));
    assert_eq!(check(scene(1, &ambient)), Ok(true));
    ambient.fail("late render failure".into());
    assert!(
        check(scene(1, &ambient))
            .unwrap_err()
            .contains("late render failure")
    );

    let mut failed = Ambient::new(true);
    failed.fail("worker disconnected".into());
    let mut live = scene(2, &failed);
    live.admission = timeout(true);
    assert!(
        ready(Some(2), &Foreground::Loading(()), Some(live), NONE_REFUSED)
            .unwrap_err()
            .contains("worker disconnected")
    );
}

#[test]
fn stage_capture_timeout_waits_through_deferral_and_until_the_live_swap() {
    for act in 1..=5 {
        let mut ambient = Ambient::new(true);
        ambient.record_draw(true);
        let mut old = scene(act, &ambient);
        let needs = Needs::from_packet(old.required.shadows, 8, Some(4)).unwrap();
        old.admission = Admission::TimedOut(needs, World::default());
        old.shadows = false;
        old.foliage = 0;
        let mut live = Some(Box::new(old));
        let mut slot = Foreground::<()>::Idle;
        let status = |slot: &Foreground<()>, live: &Option<Box<Live<'_>>>| {
            ready(Some(act), slot, live.as_deref().copied(), NONE_REFUSED)
        };
        assert_eq!(status(&slot, &live), Ok(false));
        slot = Foreground::Loading(());
        let accept = |old: &Live<'_>, new: &Live<'_>| new.replaces(Some(act), *old);
        assert!(
            slot.poll(&mut live, |_| Err(TryRecvError::Empty), accept)
                .is_none()
        );
        assert_eq!(status(&slot, &live), Ok(false));
        assert!(
            slot.poll(&mut live, |_| Ok(Ok(scene(act, &ambient))), accept)
                .is_some()
        );
        assert_eq!(status(&slot, &live), Ok(true));
    }
}

#[test]
fn stage_capture_rejected_replacement_cannot_hide_behind_visible_scene() {
    let ambient = Ambient::new(false);
    let mut old = scene(2, &ambient);
    old.admission = timeout(false);
    let mut live = Some(Box::new(old));
    let mut slot = Foreground::Loading(());
    let mut invalid = scene(2, &ambient);
    invalid.shadows = false;
    let rejected = slot.poll(
        &mut live,
        |_| Ok(Ok(invalid)),
        |old, new| new.replaces(Some(2), *old),
    );
    assert!(rejected.is_some());
    assert_eq!(slot.status(live.is_some()), None);
    assert!(
        ready(Some(2), &slot, live.as_deref().copied(), NONE_REFUSED)
            .unwrap_err()
            .contains("replacement")
    );
}

#[test]
fn stage_capture_colour_only_recovery_requires_complete_bindings_and_honours_refusal() {
    let ambient = Ambient::new(false);
    let mut old = scene(1, &ambient);
    let needs = Needs::from_packet(false, 8, Some(0)).unwrap();
    old.admission = Admission::TimedOut(needs, World::default());
    old.foliage = 0;
    assert_eq!(ready(Some(1), &IDLE, Some(old), [true, false]), Ok(false));
    assert!(ready(Some(1), &IDLE, Some(old), [false, true]).is_err());
    let complete = scene(1, &ambient);
    assert!(complete.replaces(Some(1), old));
    assert!(!complete.replaces(Some(4), old));
    for invalid in [
        Live {
            foliage: 7,
            ..complete
        },
        Live {
            cutouts: false,
            ..complete
        },
        Live {
            admission: Admission::Refused,
            ..complete
        },
        Live {
            admission: Admission::Ready,
            ..complete
        },
    ] {
        assert!(!invalid.replaces(Some(1), old));
        assert!(check(invalid).is_err());
    }
    let mut reduced = complete;
    reduced.required.foliage = 0;
    reduced.foliage = 0;
    assert!(!reduced.replaces(Some(1), old));
}

#[test]
fn stage_capture_late_refusal_only_matters_for_required_packet_kinds() {
    let ambient = Ambient::new(false);
    let mut live = scene(3, &ambient);
    live.admission = timeout(false);
    assert_eq!(ready(Some(3), &IDLE, Some(live), [false, true]), Ok(false));
    assert!(ready(Some(3), &IDLE, Some(live), [true, false]).is_err());
    live.admission = timeout(true);
    assert_eq!(
        ready(Some(3), &Foreground::Loading(()), Some(live), [false, true]),
        Ok(false)
    );
    assert!(ready(Some(3), &IDLE, Some(live), [false, true]).is_err());
    live.admission = Admission::Refused;
    assert!(check(live).is_err());
}

#[test]
fn stage_capture_admission_alone_does_not_certify_bound_layers() {
    let ambient = Ambient::new(false);
    let mut live = scene(2, &ambient);
    live.shadows = false;
    assert!(check(live).is_err());
    // Spot setup can fail before the packet reaches admission.
    live.admission = Admission::Disabled;
    assert!(check(live).is_err());
    for act in 1..=5 {
        let mut live = scene(act, &ambient);
        live.foliage -= 1;
        assert!(check(live).is_err());
        live.required.foliage = 0;
        live.foliage = 0;
        assert_eq!(check(live), Ok(true));
        live.cutouts = false;
        assert!(check(live).is_err());
    }
}

#[test]
fn first_reveal_waits_for_mixed_packet_swap_and_actual_bindings() {
    let ambient = Ambient::new(false);
    let mut scene = scene(1, &ambient);
    scene.required.foliage = 164;
    scene.foliage = 0;
    let needs = Needs::from_packet(false, 164, Some(1)).unwrap();
    let partial = World { alpha: true, stride20: true, ..World::default() };
    scene.admission = Admission::TimedOut(needs, partial);
    let now = std::time::Instant::now();
    for encoded in [false, true] {
        let mut gate = capture::Reveal::default();
        let mut old = scene;
        let pending = |gate: &mut capture::Reveal, slot: &Foreground<()>, live| {
            gate.hold(now, Some(1), slot, Some(live), NONE_REFUSED, encoded)
        };
        assert!(pending(&mut gate, &IDLE, old).unwrap().starts_with("Loading "));
        assert!(IDLE.needs_replacement(old.admission, || World { raw24: true, ..partial }));
        assert!(pending(&mut gate, &Foreground::Loading(()), old).is_some());
        old.admission = Admission::FoliageReady;
        old.foliage = 163;
        assert!(pending(&mut gate, &IDLE, old).unwrap().contains("163/164"));
        old.foliage = 164;
        assert!(pending(&mut gate, &IDLE, old).is_none());
        // Readiness without a draw must not spend the first reveal.
        assert_eq!(pending(&mut gate, &IDLE, scene).is_none(), encoded);
    }
}

#[test]
fn first_reveal_has_one_recovery_deadline_and_preserves_errors() {
    let ambient = Ambient::new(false);
    let mut live = scene(2, &ambient);
    live.admission = timeout(true);
    let now = std::time::Instant::now();
    let end = now + admission::MAX_WAIT;
    let mut gate = capture::Reveal::default();
    let mut hold = |at, slot: &Foreground<()>, refused| {
        gate.hold(at, Some(2), slot, Some(live), refused, true).unwrap()
    };
    assert!(hold(now, &IDLE, NONE_REFUSED).starts_with("Loading "));
    assert!(hold(end, &Foreground::Loading(()), NONE_REFUSED).contains("unavailable"));
    assert!(hold(end, &IDLE, NONE_REFUSED).contains("unavailable"));
    assert!(hold(end, &IDLE, [true, false]).contains("refused"));
    assert!(hold(end, &Foreground::Failed("worker stopped".into()), NONE_REFUSED)
        .contains("worker stopped"));
}

#[test]
fn first_reveal_allows_offscreen_progress_and_leaves_empty_packets_alone() {
    let mut ambient = Ambient::new(true);
    let mut gate = capture::Reveal::default();
    let now = std::time::Instant::now();
    let mut empty = scene(1, &ambient);
    empty.admission = Admission::Disabled;
    empty.required.foliage = 0;
    empty.foliage = 0;
    assert!(gate.hold(now, Some(1), &IDLE, Some(empty), NONE_REFUSED, true).is_none());
    assert!(gate.hold(now, Some(1), &IDLE, Some(scene(1, &ambient)), NONE_REFUSED, true).is_some());
    assert!(ambient.record_draw(true));
    assert!(gate.hold(now, Some(1), &IDLE, Some(scene(1, &ambient)), NONE_REFUSED, true).is_none());
}

#[test]
fn reselect_reloads_a_failed_foliage_owner_without_clearing_its_error() {
    let now = std::time::Instant::now();
    let mut ambient = Ambient::new(true);
    let mut first = capture::Reveal::default();
    assert!(ambient.record_draw(true));
    assert!(first.hold(now, Some(1), &IDLE, Some(scene(1, &ambient)), NONE_REFUSED, true).is_none());
    ambient.fail("candle failed".into());
    ambient.record_draw(true);
    let cached = scene(1, &ambient);
    // A later failure does not blank an already revealed selection.
    assert!(first.hold(now, Some(1), &IDLE, Some(cached), NONE_REFUSED, true).is_none());
    let mut next = capture::Reveal::default();
    assert!(next.hold(now, Some(1), &IDLE, Some(cached), NONE_REFUSED, true)
        .unwrap().contains("candle failed"));
    assert!(!cached.retry_on_reselect(false, NONE_REFUSED));
    assert!(cached.retry_on_reselect(true, NONE_REFUSED));
    assert!(check(cached).unwrap_err().contains("candle failed"));

    let mut fresh = Ambient::new(true);
    assert!(next.hold(now, Some(1), &IDLE, Some(scene(1, &fresh)), NONE_REFUSED, true).is_some());
    fresh.record_draw(true);
    assert!(next.hold(now, Some(1), &IDLE, Some(scene(1, &fresh)), NONE_REFUSED, true).is_none());
}

#[test]
fn reselect_keeps_recoverable_timeouts_and_rejects_terminal_bindings() {
    let ambient = Ambient::new(false);
    let mut live = scene(2, &ambient);
    assert!(!live.retry_on_reselect(true, NONE_REFUSED));
    live.admission = timeout(true);
    live.foliage = 0;
    assert!(!live.retry_on_reselect(true, NONE_REFUSED));
    assert!(live.retry_on_reselect(true, [true, false]));
    let now = std::time::Instant::now();
    let end = now + admission::MAX_WAIT;
    let mut gate = capture::Reveal::default();
    assert!(gate.hold(now, Some(2), &IDLE, Some(live), NONE_REFUSED, true).is_some());
    assert!(gate.hold(end, Some(2), &IDLE, Some(live), NONE_REFUSED, true)
        .unwrap().contains("unavailable"));
    assert!(!live.retry_on_reselect(true, NONE_REFUSED));
    let complete = scene(2, &ambient);
    assert!(complete.replaces(Some(2), live));
    assert!(gate.hold(end, Some(2), &IDLE, Some(complete), NONE_REFUSED, true).is_none());

    live.admission = Admission::Refused;
    assert!(live.retry_on_reselect(true, NONE_REFUSED));
    live.admission = Admission::Ready;
    assert!(live.retry_on_reselect(true, NONE_REFUSED));
    live.required.foliage = 0;
    assert!(!live.retry_on_reselect(true, NONE_REFUSED));
}

#[test]
fn first_reveal_waits_for_started_shadow_replacement_before_first_draw() {
    let ambient = Ambient::new(false);
    let mut complete = scene(2, &ambient);
    complete.required.foliage = 66;
    complete.foliage = 66;
    let old = Live { admission: timeout(true), foliage: 0, shadows: false, ..complete };
    let mut live = Some(Box::new(old));
    let mut gate = capture::Reveal::default();
    let start = std::time::Instant::now();
    let spawn = start + admission::MAX_WAIT / 2;
    let deadline = start + admission::MAX_WAIT;
    assert!(gate.hold(start, Some(2), &IDLE, Some(old), NONE_REFUSED, true)
        .unwrap().starts_with("Loading "));
    let mut slot = Foreground::Loading(());
    gate.replacement_started(spawn);
    let accept = |a: &Live<'_>, b: &Live<'_>| b.replaces(Some(2), *a);
    assert!(slot.poll(&mut live, |_| Err(TryRecvError::Empty), accept).is_none());
    assert!(gate.hold(deadline, Some(2), &slot, live.as_deref().copied(), NONE_REFUSED, true)
        .unwrap().starts_with("Loading "));
    let unshadowed = Live { shadows: false, ..complete };
    let partial = Live { foliage: 65, ..complete };
    assert!(!unshadowed.replaces(Some(2), old));
    assert!(!partial.replaces(Some(2), old));
    assert!(slot.poll(&mut live, |_| Ok(Ok(complete)), accept).is_some());
    assert!(gate.hold(deadline, Some(2), &slot, live.as_deref().copied(), NONE_REFUSED, true).is_none());
}

#[test]
fn first_reveal_never_renews_a_stalled_or_expired_replacement() {
    let ambient = Ambient::new(false);
    let mut old = scene(2, &ambient);
    old.admission = timeout(true);
    let start = std::time::Instant::now();
    let spawn = start + admission::MAX_WAIT / 2;
    let end = start + admission::MAX_WAIT;
    let mut gate = capture::Reveal::default();
    let loading = Foreground::Loading(());
    assert!(gate.hold(start, Some(2), &IDLE, Some(old), NONE_REFUSED, true).is_some());
    gate.replacement_started(spawn);
    gate.replacement_started(end);
    assert!(gate.hold(spawn + admission::MAX_WAIT, Some(2), &loading, Some(old), NONE_REFUSED, true)
        .unwrap().contains("unavailable"));

    let mut deferred = capture::Reveal::default();
    assert!(deferred.hold(start, Some(2), &IDLE, Some(old), NONE_REFUSED, true).is_some());
    deferred.replacement_started(end);
    assert!(deferred.hold(end, Some(2), &loading, Some(old), NONE_REFUSED, true)
        .unwrap().contains("unavailable"));
    let failed = Foreground::<()>::Failed("shadow worker failed".into());
    assert!(deferred.hold(end, Some(2), &failed, Some(old), NONE_REFUSED, true)
        .unwrap().contains("shadow worker failed"));
}

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.workspace/private/crates/d2r-bestiary-view/tests/_hook_stage_capture.rs"));
