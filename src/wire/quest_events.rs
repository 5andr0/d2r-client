//! Act environment and quest event messages: 0x53 act timer (time of day), 0x5E quest availability,
//! 0x61 cutscene exit, 0x89 quest event trigger.
//!
//! - 0x53 supplies cycle index, ticks and eclipse for the current act. The view publishes these
//!   values. Time-of-day lighting and equipment refresh (0x47) are separate concerns.
//! - 0x5E holds 37 quest availability bytes, indexed below 0x25.
//! - 0x61 ends a cutscene.
//! - 0x89 sets a bit for each event id below 0x14. Publish [`QuestEvent`] with a serial through
//!   `WireView::quest_event`. Log larger ids as unknown. Local missile, sound and countdown
//!   effects remain unresolved here.

use d2_gs::d2gs_messages::ServerMessage;

use super::Facts;

/// 0x89 event ids, nearby object or monster classes and associated missiles.txt rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestEvent {
    /// 0 resets room lighting in the Den of Evil.
    DenOfEvilLightReset,
    /// 1 triggers `Cairnstones` at object 0x11.
    CairnStonesPortal,
    /// 3 triggers wall sound sequence 0x1252 and the staff effect at object 0x98.
    PlaceHoradricStaff,
    /// 6 targets the altar (0x95). The next 0x53 ends the eclipse.
    RestoreTaintedSun,
    /// 12 triggers `DiabloAppears` at the player.
    DiabloSpawn,
    /// 13 starts a countdown of 0x5A in unknown time units.
    GameEndCountdown,
    /// 14 triggers wall sound sequence 0x1251 and a holy bolt sound at object 0x178.
    HoradricForge,
    /// 16 triggers `AnyaCenter` at object 0x1CC.
    FreeAnya,
    /// 17 triggers `Nehlithakcontrol` at monster 0x20E.
    NihlathakTransformation,
    /// 19 triggers `AncientDeathCenter` at the Ancients' altar.
    WorldstoneShake,
    /// A slot below 0x14 without a handler (2, 4, 5, 7..=11, 15, 18): the flag bit only.
    NoHandler(u8),
    /// Log ids of 0x14 and above.
    Unknown(u8),
}

impl QuestEvent {
    pub fn from_id(id: u8) -> Self {
        match id {
            0 => Self::DenOfEvilLightReset,
            1 => Self::CairnStonesPortal,
            3 => Self::PlaceHoradricStaff,
            6 => Self::RestoreTaintedSun,
            12 => Self::DiabloSpawn,
            13 => Self::GameEndCountdown,
            14 => Self::HoradricForge,
            16 => Self::FreeAnya,
            17 => Self::NihlathakTransformation,
            19 => Self::WorldstoneShake,
            n if n < 0x14 => Self::NoHandler(n),
            n => Self::Unknown(n),
        }
    }
}

/// The 0x53 environment values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Environment {
    pub cycle_index: i32,
    pub ticks: i32,
    pub eclipse: bool,
}

#[derive(Default)]
pub struct QuestEvents {
    pub environment: Option<Environment>,
    /// The cutscene id of the last 0x61.
    pub cinematic: Option<u8>,
    /// The quest availability table of 0x5E (37 entries).
    pub availability: Option<Vec<u8>>,
    /// The last 0x89 event ids, oldest first.
    pub unique_events: Vec<u8>,
    /// The last 0x89 event and its serial (counts every 0x89 of the session; the view's consumers act once per serial).
    pub last_event: Option<(u64, QuestEvent)>,
    /// Seen 0x89 ids below 0x14, one bit per id.
    pub event_flags: u32,
}

impl QuestEvents {
    pub fn on_message(&mut self, message: &ServerMessage, _facts: &Facts<'_>) -> bool {
        match message {
            ServerMessage::ActTimer(m) => {
                let env = Environment { cycle_index: m.index, ticks: m.ticks, eclipse: m.eclipse != 0 };
                let changed = self.environment != Some(env);
                self.environment = Some(env);
                changed
            }
            ServerMessage::QuestIntroFlags(m) => {
                let changed = self.availability.as_deref() != Some(m.flags.as_slice());
                self.availability = Some(m.flags.clone());
                changed
            }
            ServerMessage::Cinematic(m) => {
                self.cinematic = Some(m.cinematic);
                true
            }
            ServerMessage::UniqueEvent(m) => {
                if self.unique_events.len() == 16 {
                    self.unique_events.remove(0);
                }
                self.unique_events.push(m.event);
                let event = QuestEvent::from_id(m.event);
                if let QuestEvent::Unknown(id) = event {
                    eprintln!("wire: 0x89 event {id} >= 0x14 (the original halts); ignored");
                } else {
                    self.event_flags |= 1 << m.event;
                }
                let serial = self.last_event.map_or(1, |(n, _)| n + 1);
                self.last_event = Some((serial, event));
                true
            }
            _ => false,
        }
    }

    /// Availability of quest `index`, or None before 0x5E or outside the table.
    pub fn available(&self, index: usize) -> Option<u8> {
        self.availability.as_ref()?.get(index).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_gs::d2gs_messages::s2c;

    #[test]
    fn wire_quest_events_follow_the_classic_handler_table() {
        let handled = [0u8, 1, 3, 6, 12, 13, 14, 16, 17, 19];
        for id in 0..0x14u8 {
            let e = QuestEvent::from_id(id);
            assert_eq!(handled.contains(&id), !matches!(e, QuestEvent::NoHandler(_)), "{id}: {e:?}");
        }
        assert_eq!(QuestEvent::from_id(0x14), QuestEvent::Unknown(0x14));
        let world = crate::world::ClientWorld::new("Me");
        let facts = Facts { world: &world, now_ms: 0 };
        let mut q = QuestEvents::default();
        let event = |id| ServerMessage::UniqueEvent(s2c::UniqueEvent { event: id });
        // Each 0x89 publishes (a new serial, also for the same id); an id >= 0x14 sets no flag bit.
        assert!(q.on_message(&event(6), &facts));
        assert!(q.on_message(&event(6), &facts));
        assert!(q.on_message(&event(0x15), &facts));
        assert_eq!(q.last_event, Some((3, QuestEvent::Unknown(0x15))));
        assert_eq!(q.event_flags, 1 << 6);
        assert_eq!(q.unique_events, vec![6, 6, 0x15]);
    }
}
