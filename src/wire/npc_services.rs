//! NPC services the server drives outside the NPC menu itself: the NPC alert overlay (0x8A), the
//! NPC speech update flags (0x91) and the mercenary hire list (0x4F clears, 0x4E adds).
//!
//! - 0x8A starts the looping `npcalert` overlay (0x48, mode 3) except on the current NPC.
//!   Special sounds for class 0x216 (0x11FB / 0x11FF) and 0x14B remain unresolved.
//! - 0x91 marks speech updated for each of 12 ids within the monstats row count.
//! - 0x4F clears ten hire slots. Each 0x4E adds a name string id and seed in the first free slot.
//!   Ignore excess offers.
//! - 0x27 lists messages, 0x28 opens interaction and 0x62 ends it. Assume 0x27 already identifies
//!   the current NPC. For a known NPC, 0x28 except update type 6 clears alerts for all monsters
//!   flagged `npc`. Without monstats, treat all monsters as NPCs.
//! - Object alerts depend on object mode (ClientFn 15) and remain unresolved here.

use d2_gs::d2gs_messages::ServerMessage;

use super::strings::ClassicStrings;
use super::Facts;

/// The original's hire slots.
pub const HIRE_SLOTS: usize = 10;
/// Monster unit type (classic `UNIT_MONSTER`).
pub const UNIT_MONSTER: u8 = 1;
/// overlay.txt row 72 (0x48), the NPC alert (module notes).
pub const ALERT_OVERLAY: &str = "npcalert";

/// The monstats rows with the `npc` flag (module notes), by monstats `Id`, lower case.
pub struct NpcClasses(pub std::collections::BTreeSet<String>);

impl NpcClasses {
    pub fn parse(monstats: &[u8]) -> Result<Self, String> {
        let m = d2r_audio::tables::Tsv::parse(monstats);
        if !m.has("Id") || !m.has("npc") {
            return Err("monstats.txt: no Id / npc column".into());
        }
        Ok(Self(m.rows.iter().filter(|r| m.get(r, "npc").trim() == "1").map(|r| m.get(r, "Id").trim().to_ascii_lowercase()).collect()))
    }

    pub fn installed() -> Option<&'static NpcClasses> {
        static ROWS: std::sync::OnceLock<Option<NpcClasses>> = std::sync::OnceLock::new();
        let files = d2r_assets::gamefiles::active()?;
        ROWS.get_or_init(|| match files.read("data/global/excel/monstats.txt").map_err(|e| e.to_string()).and_then(|b| Self::parse(&b)) {
            Ok(rows) => Some(rows),
            Err(e) => {
                eprintln!("clientwire: monstats npc flag unknown: {e}");
                None
            }
        })
        .as_ref()
    }

    pub fn has(&self, monstats_id: &str) -> bool {
        self.0.contains(&monstats_id.to_ascii_lowercase())
    }
}

/// One mercenary the open hire list offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HireOffer {
    pub name_id: u16,
    pub seed: u32,
    /// The name from the installed string tables (None: not installed).
    pub name: Option<String>,
    /// The values the original shows for the offer (`hire_list`; None: no game flags, level or installed table).
    pub stats: Option<super::hire_list::RolledMerc>,
}

/// An `npcalert` overlay start on an NPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NpcAlert {
    pub unit_type: u8,
    pub unit_id: u32,
    pub at_ms: u64,
}

#[derive(Default)]
pub struct NpcServices {
    alerts: Vec<NpcAlert>,
    hire: Vec<HireOffer>,
    /// The NPC the player interacts with (0x27 .. 0x62).
    pub interacting: Option<u32>,
    /// Monstats ids whose speech 0x91 marked as updated (sorted, unique).
    pub speech_updated: Vec<u16>,
    /// The act of the last 0x91.
    pub speech_act: Option<u8>,
    /// The game's difficulty and Expansion flag from the join (`Wire::set_game`); the offer values need them.
    pub game: Option<super::hire_list::HireGame>,
    /// 2026-12-08: NPC GUID -> spawn of each held `npcalert` overlay
    /// (`unit_overlay_visual::npc_alert_commands`).
    pub alert_holds: std::collections::BTreeMap<u32, u32>,
}

impl NpcServices {
    pub fn on_message(&mut self, message: &ServerMessage, facts: &Facts<'_>) -> bool {
        match message {
            ServerMessage::NpcWantsInteract(m) => {
                if m.unit_type == UNIT_MONSTER && self.interacting == Some(m.unit_id) {
                    return false;
                }
                self.alerts.retain(|a| (a.unit_type, a.unit_id) != (m.unit_type, m.unit_id));
                self.alerts.push(NpcAlert { unit_type: m.unit_type, unit_id: m.unit_id, at_ms: facts.now_ms });
                true
            }
            ServerMessage::ActNpcFlags(m) => {
                let rows = facts.world.monsters.catalog().map(|c| c.len());
                let before = self.speech_updated.clone();
                for &id in m.flags.iter().take(12) {
                    // The original's monstats row check; without an installed table every id is kept.
                    if rows.is_none_or(|n| usize::from(id) < n) {
                        self.speech_updated.push(id);
                    }
                }
                self.speech_updated.sort_unstable();
                self.speech_updated.dedup();
                let changed = self.speech_updated != before || self.speech_act != Some(m.act);
                self.speech_act = Some(m.act);
                changed
            }
            ServerMessage::MercListStart(_) => self.clear_hire_list(),
            ServerMessage::MercForHire(m) => {
                if self.hire.len() == HIRE_SLOTS {
                    return false;
                }
                let name = ClassicStrings::installed().get(m.name_id).map(str::to_owned);
                let level = facts.world.hud.attributes.get(&crate::stash_view::STAT_LEVEL).copied();
                let stats = self.game.zip(level).zip(super::hire_list::HireTables::installed()).and_then(|((g, l), t)| {
                    t.offer(g, m.name_id, m.seed, i32::try_from(l).ok()?)
                });
                self.hire.push(HireOffer { name_id: m.name_id, seed: m.seed, name, stats });
                true
            }
            _ => false,
        }
    }

    /// 0x27 named the NPC of the interaction (module notes). The alerts stay until the 0x28.
    pub fn on_interaction(&mut self, unit_id: u32) {
        self.interacting = Some(unit_id);
    }

    /// 0x28 opened the interaction with a known NPC: every alert on a monster `is_npc` names ends (module notes).
    /// True when an alert was dropped.
    pub fn on_interaction_open(&mut self, unit_id: u32, is_npc: impl Fn(u32) -> bool) -> bool {
        self.interacting = Some(unit_id);
        self.clear_npc_alerts(is_npc)
    }

    pub(crate) fn clear_npc_alerts(&mut self, is_npc: impl Fn(u32) -> bool) -> bool {
        let before = self.alerts.len();
        self.alerts.retain(|a| !(a.unit_type == UNIT_MONSTER && is_npc(a.unit_id)));
        before != self.alerts.len()
    }

    /// 0x62 ended the interaction ([`Self::ends_interaction`]).
    pub fn on_interaction_end(&mut self) {
        self.interacting = None;
    }

    /// 0x62 type 1 closes the NPC menu regardless of GUID. Assume types 2, 4 and 6 also close it.
    /// Types 0, 3 and 5 leave the menu open.
    pub fn ends_interaction(unit_type: u8) -> bool {
        matches!(unit_type, 1 | 2 | 4 | 6)
    }

    pub fn on_removed(&mut self, unit_type: u8, unit_id: u32) -> bool {
        if self.interacting == Some(unit_id) && unit_type == UNIT_MONSTER {
            self.interacting = None;
        }
        let before = self.alerts.len();
        self.alerts.retain(|a| (a.unit_type, a.unit_id) != (unit_type, unit_id));
        before != self.alerts.len()
    }

    pub fn reset_act(&mut self) {
        self.alerts.clear();
        self.interacting = None;
    }

    pub fn alerts(&self) -> Vec<NpcAlert> {
        self.alerts.clone()
    }

    /// The overlay the host draws on each alerted NPC (overlay.txt `npcalert`; None without the table).
    pub fn alert_overlay() -> Option<super::state_overlays::OverlayRef> {
        super::state_overlays::OverlayRows::installed().and_then(|r| r.pick(ALERT_OVERLAY, 0))
    }

    /// Drop the rows without changing NPC identity, the panel, or request ownership.
    pub(super) fn clear_hire_list(&mut self) -> bool {
        let changed = !self.hire.is_empty();
        self.hire.clear();
        changed
    }

    pub fn hire_list(&self) -> &[HireOffer] {
        &self.hire
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::ClientWorld;
    use d2_gs::d2gs_messages::s2c::NpcWantsInteract;

    #[test]
    fn wire_npc_alert_ends_for_every_npc_at_the_interaction() {
        let world = ClientWorld::new("Sage");
        let facts = Facts { world: &world, now_ms: 5 };
        let mut n = NpcServices::default();
        let alert = |n: &mut NpcServices, unit_type, unit_id| n.on_message(&ServerMessage::NpcWantsInteract(NpcWantsInteract { unit_type, unit_id }), &facts);
        assert!(alert(&mut n, 1, 5) && alert(&mut n, 1, 6) && alert(&mut n, 1, 7) && alert(&mut n, 2, 9));
        // 0x27 names NPC 5: the alerts stay, and a new 0x8A for it plays nothing (the interacted NPC).
        n.on_interaction(5);
        assert_eq!(n.alerts().len(), 4);
        assert!(!alert(&mut n, 1, 5));
        // 0x28: every monster the npc flag names loses its alert (7 is not an NPC here; the object keeps its own).
        assert!(n.on_interaction_open(5, |id| id != 7));
        assert_eq!(n.alerts().iter().map(|a| (a.unit_type, a.unit_id)).collect::<Vec<_>>(), [(1, 7), (2, 9)]);
        assert!(!n.on_interaction_open(5, |id| id != 7));
        n.on_interaction_end();
        assert!(alert(&mut n, 1, 5));
        // AUTHORED monstats: the npc column.
        let t = NpcClasses::parse(b"Id\tnpc\nAkara\t1\nfallen1\t\n").unwrap();
        assert!(t.has("akara") && !t.has("Fallen1"));
    }

    #[test]
    fn npc_exclamation_alert_preserves_same_guid_objects_and_clears_on_remove_or_act_reset() {
        let world = ClientWorld::new("Sage");
        let facts = Facts { world: &world, now_ms: 10 };
        let mut n = NpcServices::default();
        let alert = |n: &mut NpcServices, unit_type, unit_id| {
            n.on_message(&ServerMessage::NpcWantsInteract(NpcWantsInteract { unit_type, unit_id }), &facts)
        };
        // Interacting with monster 5 suppresses monster 5's alert, but must not suppress object 5's alert.
        n.on_interaction(5);
        assert!(!alert(&mut n, UNIT_MONSTER, 5), "interacting NPC suppresses its own exclamation mark");
        assert!(alert(&mut n, 2, 5), "object with same GUID keeps its alert");
        assert!(alert(&mut n, UNIT_MONSTER, 6));
        assert_eq!(n.alerts().len(), 2);

        // Removing monster 6 clears only its alert.
        assert!(n.on_removed(UNIT_MONSTER, 6));
        assert_eq!(n.alerts().iter().map(|a| (a.unit_type, a.unit_id)).collect::<Vec<_>>(), [(2, 5)]);
        assert!(!n.on_removed(UNIT_MONSTER, 6));

        // Act reset clears all alerts and active interaction.
        n.reset_act();
        assert!(n.alerts().is_empty());
        assert_eq!(n.interacting, None);
    }
}
