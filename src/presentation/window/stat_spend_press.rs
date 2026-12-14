use d2_gs::ui_commands::StatPointOffer;

type Offers = [Option<StatPointOffer>; 4];

/// Offers displayed when the pointer went down, qualified by the panel draw that received it.
#[derive(Default)]
pub(super) struct StatSpendPress {
    offers: Offers,
    routed: bool,
}

impl StatSpendPress {
    pub(super) fn start(&mut self, offers: Offers) {
        *self = Self { offers, routed: false };
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn follow(&mut self, current: Offers) {
        for (pressed, current) in self.offers.iter_mut().zip(current) {
            if *pressed != current {
                *pressed = None;
            }
        }
    }

    pub(super) fn routed(&mut self, routed: bool) {
        self.routed = routed;
    }

    pub(super) fn offer(
        &self, slot: usize, current: Option<StatPointOffer>, press_frame: bool,
    ) -> Option<StatPointOffer> {
        current.filter(|offer| (press_frame || self.routed) && self.offers[slot] == Some(*offer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_gs::ui_commands::{CONFIRM_TIMEOUT_MS, UiCommandGuard, stat};

    fn select(guard: &mut UiCommandGuard, player: u32) -> Offers {
        guard.set_player(player);
        guard.on_attribute(stat::STAT_POINTS, 2);
        guard.on_attribute(stat::STRENGTH, 25);
        guard.stat_point_offers()
    }

    #[test]
    fn assigned_owner_replacement_drops_the_held_spend() {
        let mut guard = UiCommandGuard::new();
        let first = select(&mut guard, 9);
        let mut press = StatSpendPress::default();
        press.start(first);
        press.routed(true);
        assert_eq!(press.offer(0, first[0], false), first[0]);
        let replacement = select(&mut guard, 10);
        assert_eq!(press.offer(0, replacement[0], false), None);
        press.follow(replacement);
        assert_eq!(press.offer(0, select(&mut guard, 9)[0], false), None);
    }

    #[test]
    fn character_reopen_requires_a_fresh_pointer_press() {
        let offers = select(&mut UiCommandGuard::new(), 9);
        let mut press = StatSpendPress::default();
        press.start(offers);
        press.routed(true);
        press.clear();
        assert_eq!(press.offer(0, offers[0], false), None);
        press.start(offers);
        assert_eq!(press.offer(0, offers[0], false), None, "press was not drawn on the panel");
        assert_eq!(press.offer(0, offers[0], true), offers[0], "queued press and release in one frame");
        press.routed(true);
        assert_eq!(press.offer(0, offers[0], false), offers[0]);
    }

    #[test]
    fn a_missed_waiting_snapshot_cannot_rearm_a_rejected_spend() {
        let mut guard = UiCommandGuard::new();
        let first = select(&mut guard, 9);
        let mut press = StatSpendPress::default();
        press.start(first);
        press.routed(true);
        guard.spend_offered_stat_point(first[0].unwrap(), 0).unwrap();
        guard.tick(CONFIRM_TIMEOUT_MS).unwrap();
        let retry = guard.stat_point_offers();
        assert_eq!(press.offer(0, retry[0], false), None);
        press.start(retry);
        press.routed(true);
        assert_eq!(press.offer(0, retry[0], false), retry[0]);
    }
}
