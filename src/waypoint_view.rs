//! waypoint_view: the play snapshot's waypoint menu. It turns the game state's
//! `ClientWorld::waypoints` (`d2_gs::waypoints::WaypointSession`) into presentation-client's
//! `presentation::WaypointView` for `Snapshot::waypoint`. The window computes the states from it with its installed
//! levels.txt. Nothing here sends anything: the close and the travel (client 0x49) stay with the destination command
//! owner (holybolt-spiral).
//!
//! Rules:
//! - `Some` only while the session holds a server-opened menu. `None` closes the panel: after a local close, a
//!   removal of the object (0x0A), an unload (0x05) or an act load.
//! - `WaypointSession::opens` identifies the accepted menu. A room update can change the view during that open
//!   without changing its identity. When neither changes, reuse the cached `Arc` for the snapshot change key.
//! - `object` names the open menu; `history` is the latest confirmed 0x63 history.
//! - `current_level` follows `ClientWorld::current_level`. A mixed room set has no `Current` entry.
//! - No state outlives its game. The publisher lives in the play session's `Network` beside its `ClientWorld`.
//!
//! D2R parity of the 1.14d waypoint rules remains unverified.

use std::sync::Arc;

use d2_gs::waypoints::WaypointSession;

use crate::presentation::WaypointView;

/// The game state owner's cached waypoint view.
#[derive(Default)]
pub struct WaypointViews {
    cache: Option<Arc<WaypointView>>,
}

impl WaypointViews {
    /// The published menu while `session` holds one open; `None` otherwise.
    pub fn publish(&mut self, session: &WaypointSession, current_level: Option<u16>) -> Option<Arc<WaypointView>> {
        let Some(menu) = session.open() else {
            self.cache = None;
            return None;
        };
        let history = session.availability()?.0;
        let revision = session.view_revision();
        if let Some(view) = &self.cache
            && view.opened == session.opens()
            && view.object == menu.object
            && view.revision == revision
            && view.close_deferrals == session.close_deferrals()
            && view.current_level == current_level
        {
            return Some(view.clone());
        }
        let view = Arc::new(WaypointView {
            object: menu.object, history, current_level, opened: session.opens(), revision,
            close_deferrals: session.close_deferrals(),
        });
        self.cache = Some(view.clone());
        Some(view)
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic 0x63 menus without game data.
    use super::*;
    use d2_gs::waypoints::{WaypointMenu, HISTORY_MARKER, UNIT_OBJECT};

    fn menu(object: u32, word1: u16) -> WaypointMenu {
        WaypointMenu { object, history: [HISTORY_MARKER, word1, 0, 0, 0, 0, 0, 0] }
    }

    #[test]
    fn publishes_only_the_open_menu_with_its_revision_and_level() {
        let mut v = WaypointViews::default();
        let mut s = WaypointSession::new();
        assert_eq!(v.publish(&s, Some(1)), None, "nothing opened");
        s.on_menu(&menu(77, 0b11)).unwrap();
        let a = v.publish(&s, Some(3)).unwrap();
        assert_eq!(*a, WaypointView { object: 77, history: menu(77, 0b11).history, current_level: Some(3), opened: 1, revision: s.view_revision(), close_deferrals: 0 });
        let same = v.publish(&s, Some(3)).unwrap();
        assert!(Arc::ptr_eq(&a, &same), "same open and level reuse the snapshot");
        let unknown = v.publish(&s, None).unwrap();
        assert!(!Arc::ptr_eq(&a, &unknown), "missing level evidence changes the snapshot");
        assert_eq!((unknown.opened, unknown.history, unknown.current_level), (a.opened, a.history, None));
        assert!(Arc::ptr_eq(&unknown, &v.publish(&s, None).unwrap()));
        s.on_menu(&menu(77, 0b111)).unwrap();
        let b = v.publish(&s, None).unwrap();
        assert_eq!((b.opened, b.history[1], b.current_level), (2, 0b111, None), "a new server open is a new revision");
        s.on_removed(UNIT_OBJECT, 77);
        assert_eq!(v.publish(&s, None), None, "object removed");
        s.on_menu(&menu(80, 0b1)).unwrap();
        assert_eq!(v.publish(&s, Some(1)).map(|w| (w.object, w.opened)), Some((80, 3)));
        s.reset_act();
        assert_eq!(v.publish(&s, None), None, "act load");
        s.on_menu(&menu(81, 0b1)).unwrap();
        assert_eq!(s.close(), Some(81));
        assert_eq!(v.publish(&s, None), None, "local close (command owner)");
    }

    /// The host's write accounting for client 0x49 (`Network::send_waypoint_choice`): `WaypointGuard::sent` after a
    /// complete nine-byte write, `WaypointGuard::defer_close` after a zero-byte transient. Close, reopen and Travel
    /// through the confirmed arrival, on the same state the snapshot publishes.
    #[test]
    fn only_a_completed_write_retires_the_menu_and_a_zero_byte_close_republishes_it() {
        use d2_gs::waypoints::{TravelOutcome, WaypointCommand, WaypointGuard, WaypointLevels, WaypointRefusal};

        let table = WaypointLevels::from_rows([(1, 0), (3, 1), (4, 2)]);
        let mut guard = WaypointGuard::new();
        let mut s = WaypointSession::new();
        let mut v = WaypointViews::default();
        s.observe_level(Some(1));
        s.on_menu(&menu(77, 0b111)).unwrap();
        let shown = v.publish(&s, Some(1)).unwrap();
        assert_eq!((shown.object, shown.opened, shown.close_deferrals), (77, 1, 0));

        // Zero-byte close: the same accepted menu stays open. Only the deferral count changes, so the locally hidden
        // panel can come back (`WaypointPresenter::restore_deferred_close`).
        let close = guard.prepare_close(&s, 77).unwrap();
        assert_eq!(close.command().encode(), [0x49, 77, 0, 0, 0, 0, 0, 0, 0]);
        guard.defer_close(&mut s, close);
        assert_eq!((s.open().map(|m| m.object), s.opens(), s.close_deferrals()), (Some(77), 1, 1));
        let deferred = v.publish(&s, Some(1)).unwrap();
        assert_eq!((deferred.object, deferred.opened, deferred.close_deferrals), (77, 1, 1));
        assert!(!Arc::ptr_eq(&shown, &deferred), "a deferral is a new snapshot of the same open");

        // Zero-byte travel: nothing pending, the menu stays held and no close deferral is counted.
        let travel = guard.prepare_travel(&s, &table, 77, 3, Some(1)).unwrap();
        assert_eq!(travel.command().encode(), [0x49, 77, 0, 0, 0, 3, 0, 0, 0]);
        guard.defer_close(&mut s, travel);
        assert_eq!((s.is_open(), guard.pending(), s.close_deferrals()), (true, None, 1));
        assert_eq!(guard.interact(&s, 77), Err(WaypointRefusal::Held { open: 77 }));

        // Choices prepared for an earlier open neither retire the reopened menu nor count a deferral.
        let old_close = guard.prepare_close(&s, 77).unwrap();
        let old_travel = guard.prepare_travel(&s, &table, 77, 3, Some(1)).unwrap();
        s.on_menu(&menu(77, 0b111)).unwrap();
        guard.sent(&mut s, old_close, 10);
        guard.sent(&mut s, old_travel, 10);
        guard.defer_close(&mut s, old_close);
        let state = (s.open().map(|m| m.object), s.opens(), s.close_deferrals(), guard.pending());
        assert_eq!(state, (Some(77), 2, 1, None));

        // A history change during the same open makes a prepared travel stale as well.
        let before_history = guard.prepare_travel(&s, &table, 77, 3, Some(1)).unwrap();
        s.on_menu_history(&menu(77, 0b1111)).unwrap();
        guard.sent(&mut s, before_history, 10);
        assert_eq!((s.is_open(), s.opens(), guard.pending()), (true, 2, None));

        // A completed close retires exactly the open menu, and the snapshot drops it.
        let close = guard.prepare_close(&s, 77).unwrap();
        guard.sent(&mut s, close, 20);
        assert!(!s.is_open());
        assert_eq!(v.publish(&s, Some(1)), None);
        assert_eq!(guard.prepare_close(&s, 77), Err(WaypointRefusal::NotOpen));

        // Reopen, then a completed travel closes the menu and waits for the confirmed level.
        s.on_menu(&menu(77, 0b111)).unwrap();
        let reopened = v.publish(&s, Some(1)).unwrap();
        assert_eq!((reopened.opened, reopened.close_deferrals), (3, 1));
        let travel = guard.prepare_travel(&s, &table, 77, 3, Some(1)).unwrap();
        guard.sent(&mut s, travel, 30);
        assert_eq!((s.is_open(), guard.pending()), (false, Some(3)));
        assert_eq!(v.publish(&s, Some(1)), None);
        assert_eq!(guard.interact(&s, 77), Err(WaypointRefusal::Busy(3)));
        assert_eq!(guard.on_level(Some(1)), None, "still at the start");
        assert_eq!(guard.on_level(Some(3)).map(|done| (done.level, done.outcome)), Some((3, TravelOutcome::Arrived)));
        assert_eq!(guard.interact(&s, 77), Ok(WaypointCommand::Interact { object: 77 }));
    }
}
