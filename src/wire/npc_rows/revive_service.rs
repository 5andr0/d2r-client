use d2_gs::{d2gs::WorldEvent, hirelings::{HirelingDeath, PET_TYPE_HIREABLE, PetPacket}};

use crate::monster_view::ActorKey;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReviveOwner {
    pub actor: ActorKey,
    pub opened: u32,
    pub player: u32,
}

#[derive(Clone, Copy)]
enum Reply {
    Assignment,
    Clear(u32),
    Result(u32),
}

struct Pending {
    owner: ReviveOwner,
    quote: HirelingDeath,
    deadline: u64,
    reply: Reply,
}

/// Tracks only the window's wait for the revive service. Pet and transaction reducers still own their packets.
///
/// A refusal ends the wait. The 1.14d client (`NPCMENU_HandleTradePacket` in its server-wait state) ends the wait on
/// any 0x2A and returns to the menu after the refusal text. The server answers a refused 0x62 with a type-0 0x2A
/// result 9 (invalid) or 12 (not enough gold) and the unit sentinel (wiki `Connected 0x62 hireling revive request`).
/// The request gate leaves no other service waiting, so a type-0 result other than 5 is this request's refusal.
#[derive(Default)]
pub struct ReviveService {
    pending: Option<Pending>,
    stopped: Option<ReviveOwner>,
    refused: Option<u8>,
    timed_out: bool,
}

impl ReviveService {
    pub fn allows(&self, owner: ReviveOwner) -> bool {
        self.stopped != Some(owner)
    }

    pub fn waiting(&self, owner: ReviveOwner) -> bool {
        self.pending.as_ref().is_some_and(|pending| pending.owner == owner)
    }

    pub fn sent(&mut self, owner: ReviveOwner, quote: HirelingDeath, now: u64) {
        self.pending = Some(Pending { owner, quote, deadline: now.saturating_add(60_000), reply: Reply::Assignment });
        self.refused = None;
        self.timed_out = false;
    }

    /// The result code of a refusal that ended the wait, once. The caller lets the same row ask again.
    pub fn take_refused(&mut self) -> Option<u8> {
        self.refused.take()
    }

    /// True once when the local 60-second wait deadline retired an unanswered request on the still-open menu,
    /// so the caller can re-arm the Resurrect row instead of leaving it disabled.
    pub fn take_timed_out(&mut self) -> bool {
        std::mem::take(&mut self.timed_out)
    }

    /// Installed `ui.json` key (without leading `@`) for a `0x2A` revive refusal code.
    pub fn refusal_message_key(code: u8) -> &'static str {
        d2r_ui::vendor_panel::transaction::message_key(code)
            .map_or("TransactionResults9", |k| k.strip_prefix('@').unwrap_or(k))
    }

    pub fn observe(&mut self, owner: Option<ReviveOwner>, now: u64, event: Option<&WorldEvent>) {
        if self.stopped != owner {
            self.stopped = None;
        }
        if let Some(owner) = owner
            && matches!(event, Some(WorldEvent::InteractionStopped { unit_type: 1, id }) if *id == owner.actor.id.0)
        {
            self.stopped = Some(owner);
        }
        let Some(pending) = self.pending.as_mut() else { return };
        if owner != Some(pending.owner) || self.stopped == owner {
            self.pending = None;
            return;
        }
        if now >= pending.deadline {
            self.pending = None;
            self.timed_out = true;
            return;
        }
        match (pending.reply, event) {
            (Reply::Assignment, Some(WorldEvent::Pet(PetPacket::Hireling(pet))))
                if pet.owner == pending.owner.player && pet.pet_type == PET_TYPE_HIREABLE
                    && pet.name_string == u32::from(pending.quote.name_string) =>
            {
                pending.reply = Reply::Clear(pet.pet);
            }
            (Reply::Clear(pet), Some(WorldEvent::Pet(PetPacket::HirelingDied { name_string: 0xffff, revive_cost: 0 }))) => {
                pending.reply = Reply::Result(pet);
            }
            (Reply::Result(pet), Some(WorldEvent::TradeResult(result)))
                if result.transaction_type == 0 && result.result == 5 && result.unit_guid == pet =>
            {
                self.pending = None;
            }
            (_, Some(WorldEvent::TradeResult(result))) if result.transaction_type == 0 && result.result != 5 => {
                self.pending = None;
                self.refused = Some(result.result);
            }
            (_, Some(WorldEvent::Pet(PetPacket::HirelingDied { name_string, .. }))) if *name_string != 0xffff => {
                pending.reply = Reply::Assignment;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_gs::hirelings::HirelingAssign;
    use d2_gs::merchant_trade::TradeResult;
    use d2_gs::monsters::ServerUnitId;

    const KASHYA: u32 = 10;
    const PLAYER: u32 = 2;
    const MERC: u32 = 12;
    const QUOTE: HirelingDeath = HirelingDeath { name_string: 0x0D63, revive_cost: 480 };

    fn owner(opened: u32) -> ReviveOwner {
        ReviveOwner { actor: ActorKey { id: ServerUnitId(KASHYA), spawn: 1 }, opened, player: PLAYER }
    }

    fn receipt(result: u8, unit_guid: u32) -> WorldEvent {
        WorldEvent::TradeResult(TradeResult { transaction_type: 0, result, unknown: 0, unit_guid, gold: 0 })
    }

    fn reassigned() -> WorldEvent {
        WorldEvent::Pet(PetPacket::Hireling(HirelingAssign {
            pet_type: PET_TYPE_HIREABLE,
            monster_class: 271,
            owner: PLAYER,
            pet: MERC,
            name_seed: 7,
            name_string: u32::from(QUOTE.name_string),
        }))
    }

    /// The retained Kashya success: 0x81 for the owner's hireling, the 0x9B clear, then the type-0/result-5 receipt.
    #[test]
    fn revive_wait_settles_on_the_retained_success_order_only() {
        let mut s = ReviveService::default();
        let o = Some(owner(1));
        s.sent(owner(1), QUOTE, 0);
        assert!(s.waiting(owner(1)));
        // A result-5 receipt before the reassignment and the clear does not settle it.
        s.observe(o, 1, Some(&receipt(5, MERC)));
        assert!(s.waiting(owner(1)));
        s.observe(o, 2, Some(&reassigned()));
        s.observe(o, 3, Some(&WorldEvent::Pet(PetPacket::HirelingDied { name_string: 0xffff, revive_cost: 0 })));
        assert!(s.waiting(owner(1)));
        s.observe(o, 4, Some(&receipt(5, MERC + 1)));
        assert!(s.waiting(owner(1)), "the receipt must name the revived hireling");
        s.observe(o, 5, Some(&receipt(5, MERC)));
        assert!(!s.waiting(owner(1)));
        assert_eq!(s.take_refused(), None, "a success is no refusal");
    }

    /// 1.14d refusals (9 invalid, 12 not enough gold, unit sentinel) end the wait at once and are reported once.
    #[test]
    fn revive_refusal_ends_the_wait_and_reports_its_code_once() {
        for code in [9, 12] {
            let mut s = ReviveService::default();
            s.sent(owner(1), QUOTE, 0);
            s.observe(Some(owner(1)), 10, Some(&receipt(code, u32::MAX)));
            assert!(!s.waiting(owner(1)), "code {code}");
            assert_eq!(s.take_refused(), Some(code));
            assert_eq!(s.take_refused(), None);
            assert!(s.allows(owner(1)), "the menu stays usable");
        }
        // A non-zero transaction type is another service's receipt.
        let mut s = ReviveService::default();
        s.sent(owner(1), QUOTE, 0);
        let other = WorldEvent::TradeResult(TradeResult { transaction_type: 1, result: 12, unknown: 0, unit_guid: u32::MAX, gold: 0 });
        s.observe(Some(owner(1)), 10, Some(&other));
        assert!(s.waiting(owner(1)));
        // Without a pending request a refusal is not recorded.
        let mut idle = ReviveService::default();
        idle.observe(Some(owner(1)), 10, Some(&receipt(12, u32::MAX)));
        assert_eq!(idle.take_refused(), None);
    }

    /// Deadline, another open or actor, and the NPC's type-1 stop retire the wait without a refusal.
    #[test]
    fn revive_wait_retires_on_deadline_other_open_and_stop() {
        let mut s = ReviveService::default();
        s.sent(owner(1), QUOTE, 100);
        s.observe(Some(owner(1)), 60_099, None);
        assert!(s.waiting(owner(1)));
        assert!(!s.take_timed_out());
        s.observe(Some(owner(1)), 60_100, None);
        assert!(!s.waiting(owner(1)), "60 s deadline");
        assert!(s.take_timed_out(), "timeout reported once so the caller can rearm the row");
        assert!(!s.take_timed_out());

        assert_eq!(ReviveService::refusal_message_key(12), "TransactionResults10");
        assert_eq!(ReviveService::refusal_message_key(9), "TransactionResults9");

        s.sent(owner(1), QUOTE, 0);
        s.observe(Some(owner(2)), 1, None);
        assert!(!s.waiting(owner(1)) && !s.waiting(owner(2)), "a fresh menu open retires the wait");

        s.sent(owner(2), QUOTE, 0);
        s.observe(Some(owner(2)), 1, Some(&WorldEvent::InteractionStopped { unit_type: 1, id: KASHYA }));
        assert!(!s.waiting(owner(2)));
        assert!(!s.allows(owner(2)), "the stopped interaction offers no row");
        s.observe(Some(owner(3)), 2, None);
        assert!(s.allows(owner(3)));
        assert_eq!(s.take_refused(), None);
    }
}
