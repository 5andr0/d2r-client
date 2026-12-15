//! The window's Party screen (owned by player-companions): the shared `d2r_ui::party_panel` widget fed with the
//! published roster ([`crate::party_feed::PartyView`]).
//!
//! - Opened by the Party Screen key (key file command id [`PARTY_COMMAND`]) and the mini menu's party button, at
//!   the left panel's place (installed `partypanelhd.json` `$LeftPanelRect`, `PanelKind::Party`). It opens without a
//!   roster too and then lists nobody (HYPOTHESIS: the original screen opens in a game without other players).
//! - INVITE (party state 0) and ACCEPT (state 2) queue [`super::Action::PartyInvite`] / [`super::Action::PartyAccept`]
//!   with the player's GUID; the game state owner sends client 0x5E 6 / 8 only while the published roster still
//!   allows it, one at a time (`d2_gs::party_roster::PartyRequests`). The party changes only when the
//!   server's roster messages say so. Leave queues [`super::Action::PartyLeave`]; the game state owner resolves
//!   the current local GUID and rechecks the shared party before sending 0x5E 9.
//! - Other buttons only log clicks under `--trace`. Close is local.
//! - Class names: the installed `playerclass.txt` `Code` of the 0x5B class id (presentation tables).
use d2r_ui::assets::Assets;
use d2r_ui::draw::Rect;
use d2r_ui::party_panel::{Invite, PartyEvent, PartyFrame, PartyLayout, PartyMember, PartyPanel};
use d2r_ui::ui::Ui;
use d2_gs::party_roster::PartyState;

use crate::party_feed::PartyView;

/// Key file command id of the Party Screen. MEASURED: the host's `asd.key` and `Custom.key` bind id 2 to P, the
/// public default of "Party Screen". `game_keys` names no command for it; it is read by id (`GameKeys::by_id`).
pub const PARTY_COMMAND: u32 = 2;

/// Confirmed local hero entry for the Party panel roster (keeps solo/multiplayer Party panel
/// populated with the hero's live name, level, class, and current area without self-action buttons).
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalPartyRow<'a> {
    pub name: &'a str,
    pub class_code: Option<&'a str>,
    pub level: Option<u32>,
    pub area: Option<&'a str>,
}

#[derive(Default)]
pub struct PartyPresenter {
    /// None: the installed layout could not be read (logged); the screen stays closed.
    layout: Option<PartyLayout>,
    panel: PartyPanel,
    /// The requests of this frame for the game state owner.
    requests: Vec<super::Action>,
}

/// The request an `InviteButton` click asks for: by the member's published party state (module note).
/// Hostile players in either direction cannot be invited or accepted.
fn invite_request(member: &crate::party_feed::PartyMemberView) -> Option<super::Action> {
    if member.hostile() == Some(true) || member.hostile_to_you() == Some(true) {
        return None;
    }
    match member.state? {
        PartyState::CanInvite => Some(super::Action::PartyInvite { player: member.player }),
        PartyState::InvitedBy => Some(super::Action::PartyAccept { player: member.player }),
        // State 4 cancels our invitation. Party states 0, 4 and 2 use subcommands 6, 7 and 8 of 0x5E.
        PartyState::Invited => Some(super::Action::PartyCancel { player: member.player }),
        _ => None,
    }
}

fn loot_request(view: &PartyView, member: usize) -> Option<super::Action> {
    if view.hardcore != Some(true) {
        return None;
    }
    let target = view.members.get(member)?;
    Some(super::Action::PartyLoot { player: target.player, allow: !target.loot()? })
}

fn invite_of(state: PartyState) -> Option<Invite> {
    match state {
        PartyState::CanInvite => Some(Invite::CanInvite),
        PartyState::InParty => Some(Invite::InParty),
        PartyState::InvitedBy => Some(Invite::InvitedBy),
        PartyState::Invited => Some(Invite::Invited),
        PartyState::Other(_) => None,
    }
}

impl PartyPresenter {
    pub fn load(assets: &Assets) -> Self {
        let layout = PartyLayout::load(assets).map_err(|e| eprintln!("d2r-client presentation: party layout not read: {e}")).ok();
        for e in layout.iter().flat_map(|l| &l.errors) {
            eprintln!("d2r-client presentation: party layout: {e}");
        }
        Self { layout, ..Self::default() }
    }

    /// Reload party panel layout live when Large Font Mode toggles.
    pub fn reload_layout(&mut self, assets: &Assets) {
        if let Ok(layout) = PartyLayout::load(assets) {
            self.layout = Some(layout);
        }
    }

    pub fn is_open(&self) -> bool {
        self.panel.is_open()
    }

    /// The Party Screen key or the mini menu button. True when it opened; the caller then makes room on the left.
    pub fn toggle(&mut self, trace: bool) -> bool {
        if self.panel.is_open() {
            self.panel.set_open(false);
            return false;
        }
        if self.layout.is_none() {
            if trace {
                eprintln!("d2r-client ui: party screen: no layout, nothing opened");
            }
            return false;
        }
        self.panel.set_open(true);
        true
    }

    /// The screen can open (its layout was read).
    pub fn ready(&self) -> bool {
        self.layout.is_some()
    }

    /// A local close (Esc, another left panel).
    pub fn close(&mut self) {
        self.panel.set_open(false);
    }

    pub fn block_input(&mut self, blocked: bool) {
        self.panel.block_input(blocked);
    }

    /// The requests queued since the last call (module note).
    pub fn take_requests(&mut self) -> Vec<super::Action> {
        std::mem::take(&mut self.requests)
    }

    /// The open screen's rect, for the world pointer pass (None while closed).
    pub fn bounds(&self, u: &Ui<'_>) -> Option<Rect> {
        self.layout.as_ref().filter(|_| self.panel.is_open()).map(|l| PartyPanel::bounds(u, l))
    }

    /// Draws the open screen. `class_code`: the installed `playerclass.txt` `Code` of a class id.
    /// `level_name`: the installed localized area name of a `levels.txt` `Id` (from S2C 0x7F).
    #[allow(clippy::too_many_arguments)]
    pub fn draw<'t>(
        &mut self,
        u: &mut Ui<'_>,
        view: Option<&PartyView>,
        class_code: &dyn Fn(u8) -> Option<&'t str>,
        level_name: &dyn Fn(u16) -> Option<&'t str>,
        game_name: Option<&str>,
        local: Option<LocalPartyRow<'_>>,
        trace: bool,
    ) {
        let Some(l) = self.layout.as_ref() else { return };
        let mut members: Vec<PartyMember<'_>> = view
            .map(|v| v.members.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|m| PartyMember {
                name: &m.name,
                class_code: class_code(m.class),
                level: Some(u32::from(m.level)),
                area: m.area.and_then(level_name),
                party: m.party,
                invite: m.state.and_then(invite_of),
                loot: m.loot(),
                squelch: m.squelch(),
                hostile: m.hostile(),
                hostile_to_you: m.hostile_to_you(),
                is_local: false,
            })
            .collect();
        if d2r_ui::party_panel::party_panel_polish_on()
            && let Some(hero) = local.filter(|h| !h.name.trim().is_empty())
            && !members.iter().any(|m| m.name.eq_ignore_ascii_case(hero.name))
        {
            members.push(PartyMember {
                name: hero.name,
                class_code: hero.class_code,
                level: hero.level,
                area: hero.area,
                party: view.and_then(|v| v.local_party),
                invite: None,
                loot: None,
                squelch: None,
                hostile: None,
                hostile_to_you: None,
                is_local: true,
            });
        }
        let shown_game = d2r_ui::party_panel::party_panel_polish_on()
            .then(|| game_name.map(str::trim).filter(|s| !s.is_empty()))
            .flatten();
        let frame = PartyFrame {
            members: &members,
            local_party: view.and_then(|v| v.local_party),
            hardcore: view.and_then(|v| v.hardcore),
            game_name: shown_game,
            password: None,
        };
        let event = self.panel.draw(u, l, &frame);
        let request = match event {
            Some(PartyEvent::Invite { member }) => {
                view.and_then(|v| v.members.get(member)).and_then(invite_request)
            }
            Some(PartyEvent::LeaveParty) => Some(super::Action::PartyLeave),
            _ => None,
        };
        if let Some(action) = request {
            self.requests.push(action);
            return;
        }
        // The squelch / hostile buttons queue the 0x5D relation toggle (`wire::commands`).
        if let Some(action) = view.and_then(|v| super::party_relations::relation_request(v, event)) {
            self.requests.push(action);
            return;
        }
        if let Some(PartyEvent::ToggleLoot { member }) = event {
            if let Some(action) = view.and_then(|v| loot_request(v, member)) {
                self.requests.push(action);
                return;
            }
        }
        if trace {
            match event {
                None | Some(PartyEvent::Close) => {}
                Some(e) => {
                    let who = |i: usize| view.and_then(|v| v.members.get(i)).map_or("?", |m| m.name.as_str());
                    let target = match e {
                        PartyEvent::Invite { member }
                        | PartyEvent::ToggleLoot { member }
                        | PartyEvent::ToggleSquelch { member }
                        | PartyEvent::ToggleHostile { member } => who(member),
                        _ => "",
                    };
                    eprintln!("d2r-client ui: party screen {e:?} {target}: not sent (no confirmed request for it)");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn party_states_map_to_the_widget_and_unknown_values_stay_empty() {
        assert_eq!(invite_of(PartyState::from_raw(0)), Some(Invite::CanInvite));
        assert_eq!(invite_of(PartyState::from_raw(1)), Some(Invite::InParty));
        assert_eq!(invite_of(PartyState::from_raw(2)), Some(Invite::InvitedBy));
        assert_eq!(invite_of(PartyState::from_raw(4)), Some(Invite::Invited));
        assert_eq!(invite_of(PartyState::from_raw(3)), None);
    }

    #[test]
    fn the_invite_button_asks_for_invite_or_accept_by_the_published_state() {
        use crate::party_feed::PartyMemberView;
        let m = |state| PartyMemberView { player: 7, class: 3, name: "Paly".into(), level: 24, party: None, state, flags: None, flags_to_you: None, area: None };
        assert_eq!(invite_request(&m(Some(PartyState::CanInvite))), Some(super::super::Action::PartyInvite { player: 7 }));
        assert_eq!(invite_request(&m(Some(PartyState::InvitedBy))), Some(super::super::Action::PartyAccept { player: 7 }));
        assert_eq!(invite_request(&m(Some(PartyState::Invited))), Some(super::super::Action::PartyCancel { player: 7 }));
        for state in [None, Some(PartyState::InParty), Some(PartyState::Other(3))] {
            assert_eq!(invite_request(&m(state)), None, "{state:?}");
        }
        // Hostile players in either direction cannot receive or accept invites.
        let mut hostile_out = m(Some(PartyState::CanInvite));
        hostile_out.flags = Some(d2_gs::party_roster::relation::HOSTILE);
        assert_eq!(invite_request(&hostile_out), None);
        let mut hostile_in = m(Some(PartyState::InvitedBy));
        hostile_in.flags_to_you = Some(d2_gs::party_roster::relation::HOSTILE);
        assert_eq!(invite_request(&hostile_in), None);
        let mut p = PartyPresenter::default();
        assert!(p.take_requests().is_empty());
    }

    #[test]
    fn party_loot_uses_the_clicked_members_published_permission() {
        let mut view = crate::party_feed::offline_sample();
        assert_eq!(loot_request(&view, 0), None);
        view.hardcore = Some(true);
        assert_eq!(loot_request(&view, 0), Some(super::super::Action::PartyLoot { player: 2, allow: true }));
        view.members[0].flags = Some(d2_gs::party_roster::relation::LOOT);
        assert_eq!(loot_request(&view, 0), Some(super::super::Action::PartyLoot { player: 2, allow: false }));
        assert_eq!(loot_request(&view, 99), None);
        view.members[0].flags = None;
        assert_eq!(loot_request(&view, 0), None);
    }

    #[test]
    fn without_a_layout_the_screen_stays_closed() {
        let mut p = PartyPresenter::default();
        assert!(!p.toggle(false));
        assert!(!p.is_open());
    }
}
