mod restore_tests {
    use super::*;
    use crate::chronicle::{self as rewards, RewardSender};
    use d2_gs::stash::{BACKLIGHT, FOOTPRINTS, PORTAL, rewards_frame};

    // Keep the real pending slot, nonce allocation, frame decoder and projection
    // cache. Capture the request at the point where a socket would write it.
    #[derive(Default)]
    struct Capture(Option<Request>);

    impl RewardSender for Capture {
        fn send_reward(&mut self, generation: u64, action: Action) -> io::Result<bool> {
            active(false, |state| {
                state.send(generation, |nonce| {
                    assert!(self.0.is_none());
                    self.0 = Some(Request { nonce, generation, action });
                    Ok(())
                })
            })
        }
    }

    fn restore_once() -> Option<Request> {
        let mut capture = Capture::default();
        rewards::restore(&mut capture).unwrap();
        capture.0
    }

    fn expect_restore(generation: u64, nonce: u32, state: u32) -> Request {
        let request = restore_once().expect("eligible automatic restore");
        assert_eq!((request.generation, request.nonce), (generation, nonce));
        assert_eq!(request.action, Action::Reward { state, enabled: true });
        assert!(rewards::view().unwrap().pending);
        assert!(restore_once().is_none());
        request
    }

    fn notify(generation: u64, owner: u32, mask: u8) {
        receive(&rewards_frame(generation, owner, mask).unwrap(), 0).unwrap();
    }

    fn published(generation: u64, pending: bool, enabled: [bool; 3]) {
        let view = rewards::view().unwrap();
        assert_eq!((view.generation, view.pending), (generation, pending));
        assert_eq!(view.progress.enabled, enabled);
        assert_eq!(rewards::enabled(), enabled);
    }

    #[test]
    fn restore_serializes_late_owner_mask_and_next_confirmation() {
        let _guard = install(None);
        checkpoint(1, false).unwrap();
        rewards::seed_restore_inputs([true; 3], [true; 3]);
        notify(1, 8, BACKLIGHT | FOOTPRINTS);
        notify(1, 5, PORTAL);
        assert!(restore_once().is_none());
        rewards::set_local_player(Some(5));
        published(1, false, [false, false, true]);

        let first = expect_restore(1, 1, 218);
        receive(&first.result(1, true).unwrap(), 0).unwrap();
        published(1, true, [false, false, true]);
        assert!(restore_once().is_none());
        checkpoint(2, false).unwrap();
        published(2, false, [false, false, true]);

        let second = expect_restore(2, 2, 219);
        notify(2, 5, PORTAL | BACKLIGHT);
        published(2, true, [true, false, true]);
        notify(2, 8, 0);
        assert_eq!(rewards::owners(), vec![(5, PORTAL | BACKLIGHT), (8, 0)]);
        notify(2, 5, PORTAL | BACKLIGHT | FOOTPRINTS);
        published(2, true, [true, false, true]);
        receive(&second.result(2, true).unwrap(), 0).unwrap();
        published(2, true, [true, false, true]);
        checkpoint(3, false).unwrap();
        published(3, false, [true; 3]);
        assert!(restore_once().is_none());
    }

    #[test]
    fn restore_reconnect_after_unconfirmed_owner_mask_restarts_nonce_and_attempts() {
        for timeout in [false, true] {
            {
                let _guard = install(None);
                checkpoint(1, false).unwrap();
                rewards::seed_restore_inputs([false, false, true], [true; 3]);
                rewards::set_local_player(Some(5));
                let request = expect_restore(1, 1, 220);
                notify(1, 5, PORTAL);
                notify(1, 8, BACKLIGHT);
                receive(&request.result(1, true).unwrap(), 0).unwrap();
                published(1, true, [false; 3]);
                if timeout {
                    let error = active((), |state| {
                        let deadline = state.pending.as_ref().unwrap().sent_at + REQUEST_TIMEOUT;
                        state.check_timeout(deadline)
                    }).unwrap_err();
                    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
                    assert!(rewards::owners().is_empty());
                    assert!(rewards::view().is_none());
                    assert!(restore_once().is_none());
                }
            }
            assert!(current().is_none());
            let _guard = install(None);
            assert!(rewards::owners().is_empty());
            checkpoint(1, false).unwrap();
            rewards::seed_restore_inputs([false, false, true], [true; 3]);
            assert!(restore_once().is_none());
            rewards::set_local_player(Some(5));
            published(1, false, [false; 3]);
            let retry = expect_restore(1, 1, 220);
            checkpoint(2, false).unwrap();
            published(2, true, [false; 3]);
            receive(&retry.result(2, false).unwrap(), 0).unwrap();
            published(2, false, [false; 3]);
            assert!(restore_once().is_none());
            notify(2, 5, PORTAL);
            published(2, false, [false, false, true]);
            notify(2, 5, 0);
            published(2, false, [false; 3]);
            assert!(restore_once().is_none());
        }
    }
}
