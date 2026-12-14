//! Town portals (0x60 warp destination, 0x82 portal link) and the local player's portal flags (0x5F).
//!
//! - 0x60 sets the destination area and accumulates portal flags 1 and 2. Their meanings are
//!   unknown. Expected classes are 0x3B and 0x3C, but this view does not check the object registry.
//! - 0x82 attaches the owner name to the source portal and to the target unless its id is -1.
//!   The roster tracks the owner's portal.
//! - 0x5F updates the local player's portal flags.

use d2_gs::d2gs_messages::{text, ServerMessage};

use super::Facts;

/// Object unit type (classic `UNIT_OBJECT`).
pub const UNIT_OBJECT: u8 = 2;

/// One portal object as the server described it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortalView {
    pub unit_id: u32,
    /// The OR of every 0x60 flag byte (bits 1 and 2).
    pub flags: u8,
    /// The destination area of 0x60.
    pub area: Option<u8>,
    /// The owner of 0x82 (roster player id and name).
    pub owner_id: Option<u32>,
    pub owner_name: Option<String>,
    /// The linked portal object of 0x82 (the other end).
    pub linked: Option<u32>,
}

#[derive(Default)]
pub struct Portals {
    portals: Vec<PortalView>,
    /// The local player's portal flags (0x5F).
    pub player_flags: Option<u32>,
}

impl Portals {
    fn entry(&mut self, unit_id: u32) -> &mut PortalView {
        if let Some(i) = self.portals.iter().position(|p| p.unit_id == unit_id) {
            return &mut self.portals[i];
        }
        self.portals.push(PortalView { unit_id, ..PortalView::default() });
        self.portals.last_mut().unwrap()
    }

    pub fn on_message(&mut self, message: &ServerMessage, _facts: &Facts<'_>) -> bool {
        match message {
            ServerMessage::TownPortalState(m) => {
                let p = self.entry(m.unit_id);
                let before = p.clone();
                p.area = Some(m.area);
                p.flags |= m.flags & 3;
                *p != before
            }
            ServerMessage::PortalOwner(m) => {
                let name = text(&m.owner_name[..m.owner_name.len().min(16)]);
                let mut changed = false;
                for (unit, other) in [(m.portal_id, m.target_portal_id), (m.target_portal_id, m.portal_id)] {
                    if unit == u32::MAX {
                        continue;
                    }
                    let p = self.entry(unit);
                    let before = p.clone();
                    p.owner_id = Some(m.owner_id);
                    p.owner_name = Some(name.clone());
                    p.linked = (other != u32::MAX).then_some(other);
                    changed |= *p != before;
                }
                changed
            }
            ServerMessage::PortalFlags(m) => {
                let changed = self.player_flags != Some(m.flags);
                self.player_flags = Some(m.flags);
                changed
            }
            _ => false,
        }
    }

    pub fn on_removed(&mut self, unit_type: u8, unit_id: u32) -> bool {
        if unit_type != UNIT_OBJECT {
            return false;
        }
        let before = self.portals.len();
        self.portals.retain(|p| p.unit_id != unit_id);
        before != self.portals.len()
    }

    pub fn reset_act(&mut self) {
        self.portals.clear();
    }

    pub fn views(&self) -> Vec<PortalView> {
        self.portals.clone()
    }
}
