use super::{CHAOS_FIRST, DRAWN_FRAMES, Duration, LOAD_TIME, MONSTER_TIME, Warmup};

const MODEL: Option<&str> = Some("Loading the model...");
const FLOOR: Option<&str> = Some("Loading the Chaos stone floor...");

#[test]
fn cold_model_and_floor_must_both_finish_before_counting_draws() {
    let mut wait = Warmup::new(Duration::ZERO);
    wait.observe(Duration::from_secs(1), true, false, true, MODEL)
        .unwrap();
    wait.observe(Duration::from_secs(12), true, false, true, MODEL)
        .unwrap();
    wait.observe(Duration::from_secs(19), true, true, true, FLOOR)
        .unwrap();
    assert_eq!(wait.drawn, 0);
    for frame in 1..=DRAWN_FRAMES {
        wait.observe(Duration::from_secs(20), true, true, true, None)
            .unwrap();
        assert_eq!(wait.drawn, frame);
    }
}

#[test]
fn incomplete_scenery_blocks_a_visible_actor_and_resets_the_streak() {
    let mut wait = Warmup::new(CHAOS_FIRST);
    wait.observe(Duration::ZERO, true, true, false, None)
        .unwrap();
    assert_eq!(wait.drawn, 0);
    assert_eq!(wait.deadline, LOAD_TIME + CHAOS_FIRST);
    wait.observe(MONSTER_TIME, true, true, true, None).unwrap();
    assert_eq!(wait.drawn, 1);
    wait.observe(MONSTER_TIME, true, true, false, None).unwrap();
    assert_eq!(wait.drawn, 0);
    let failure = "Stone floor unavailable. See the viewer log.";
    assert_eq!(
        wait.observe(MONSTER_TIME, true, true, false, Some(failure)),
        Err(failure)
    );
}

#[test]
fn missing_or_detached_view_cannot_claim_load_time() {
    for (attached, status) in [(false, MODEL), (true, None)] {
        let mut wait = Warmup::new(Duration::ZERO);
        wait.observe(MONSTER_TIME, attached, false, true, status)
            .unwrap();
        assert_eq!(wait.deadline, MONSTER_TIME);
        assert!(
            wait.observe(
                MONSTER_TIME + Duration::from_millis(1),
                true,
                true,
                true,
                None
            )
            .is_err()
        );
    }
}

#[test]
fn changing_loading_text_does_not_move_the_deadline() {
    for extra in [Duration::ZERO, CHAOS_FIRST] {
        let mut wait = Warmup::new(extra);
        for line in [MODEL, Some("Preparing backdrop (1 s)..."), FLOOR] {
            wait.observe(MONSTER_TIME, true, false, true, line).unwrap();
            assert_eq!(wait.deadline, LOAD_TIME + extra);
        }
        assert!(
            wait.observe(
                LOAD_TIME + extra + Duration::from_secs(1),
                true,
                false,
                true,
                MODEL
            )
            .is_err()
        );
    }
}

#[test]
fn late_first_draw_gets_one_bounded_streak_even_if_the_actor_flickers() {
    let mut wait = Warmup::new(Duration::ZERO);
    wait.observe(Duration::ZERO, true, false, true, MODEL)
        .unwrap();
    wait.observe(LOAD_TIME, true, true, true, None).unwrap();
    assert_eq!(wait.drawn, 1);
    let deadline = LOAD_TIME + MONSTER_TIME;
    wait.observe(deadline, true, false, true, None).unwrap();
    assert_eq!(wait.drawn, 0);
    wait.observe(deadline, true, true, true, None).unwrap();
    assert_eq!(wait.drawn, 1);
    assert_eq!(wait.deadline, deadline);
    assert!(
        wait.observe(deadline + Duration::from_secs(1), true, true, true, None)
            .is_err()
    );
}

#[test]
fn activity_starts_on_its_first_ready_pose_and_reports_failures() {
    let mut wait = Warmup::new(Duration::ZERO);
    for _ in 0..2 {
        wait.observe(
            Duration::ZERO,
            true,
            false,
            true,
            Some("Loading animation effects..."),
        )
        .unwrap();
        assert_eq!(wait.drawn, 0);
    }
    wait.observe(Duration::from_secs(1), true, true, true, None)
        .unwrap();
    assert_eq!(wait.drawn, 1);

    let mut failed = Warmup::new(Duration::ZERO);
    let failure = "Render view: the load thread stopped";
    assert_eq!(
        failed.observe(Duration::ZERO, true, false, true, Some(failure)),
        Err(failure)
    );
    assert_eq!(failed.drawn, 0);
}
