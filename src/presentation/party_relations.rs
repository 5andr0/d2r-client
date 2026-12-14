//! The Party screen's squelch and hostile buttons (`d2r_ui::party_panel::PartyEvent`) as
//! [`crate::wire::commands::WireCommand::Relation`] requests (client 0x5D 3 / 4).
//!
//! Squelch (flag 4, 0x5D 3) and hostile (flag 8, 0x5D 4) request the opposite of the published flag
//! (`PartyMemberView::squelch` / `hostile`, server 0x8C / 0x75). Show changes only after confirmation.
//! Leave the button inert for an unknown flag.
//!
//! The gate is `d2_gs::party_roster::RelationRequests`: one toggle at a time; hostile only
//! in town with both roster levels at least 9. Invalid requests may get no reply. A second declaration within
//! 60 s receives 0x5A 0x10, which the message lines show as
//! `strHostileTimeout` (`wire::event_text`).
//!
//! Declaring hostility toward a party member leaves the party on the server. Wait for the roster update
//! without sending 0x5E. Chat ignore behavior remains unresolved. There is no session ignore list and the
//! installed layout has no event for the separate listen action (0x5D 2).

use d2r_ui::party_panel::PartyEvent;
use d2_gs::party_roster::RelationKind;

use crate::party_feed::PartyView;
use crate::wire::commands::WireCommand;

/// The relation request of a squelch / hostile click (module note); None for other events or an unpublished flag.
pub(super) fn relation_request(view: &PartyView, event: Option<PartyEvent>) -> Option<super::Action> {
    let (kind, member) = match event? {
        PartyEvent::ToggleSquelch { member } => (RelationKind::Squelch, member),
        PartyEvent::ToggleHostile { member } => (RelationKind::Hostile, member),
        _ => return None,
    };
    let m = view.members.get(member)?;
    let current = match kind {
        RelationKind::Squelch => m.squelch(),
        _ => m.hostile(),
    }?;
    Some(super::Action::Wire(WireCommand::Relation { kind, player: m.player, on: !current }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::party_feed::PartyMemberView;
    use d2_gs::party_roster::relation;

    #[test]
    fn wire_party_relation_buttons_ask_for_the_opposite_of_the_published_flag() {
        let member = |flags| PartyMemberView {
            player: 7,
            class: 3,
            name: "Paly".into(),
            level: 24,
            party: None,
            state: None,
            flags,
            flags_to_you: None,
            area: None,
        };
        let view = |flags| PartyView { revision: 1, local: 1, local_party: None, members: vec![member(flags)], hardcore: Some(false) };
        let ask = |flags, event| relation_request(&view(flags), Some(event));
        let squelch = PartyEvent::ToggleSquelch { member: 0 };
        let hostile = PartyEvent::ToggleHostile { member: 0 };
        let wire = |kind, on| Some(super::super::Action::Wire(WireCommand::Relation { kind, player: 7, on }));
        assert_eq!(ask(Some(0), squelch), wire(RelationKind::Squelch, true));
        assert_eq!(ask(Some(relation::SQUELCH), squelch), wire(RelationKind::Squelch, false));
        assert_eq!(ask(Some(0), hostile), wire(RelationKind::Hostile, true));
        assert_eq!(ask(Some(relation::HOSTILE | relation::SQUELCH), hostile), wire(RelationKind::Hostile, false));
        // Unpublished flags, another member and other events ask for nothing.
        assert_eq!(ask(None, squelch), None);
        assert_eq!(relation_request(&view(Some(0)), Some(PartyEvent::ToggleSquelch { member: 1 })), None);
        assert_eq!(ask(Some(0), PartyEvent::ToggleLoot { member: 0 }), None);
        assert_eq!(relation_request(&view(Some(0)), None), None);
    }
}
