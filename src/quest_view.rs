//! quest_view: the play snapshot's quest log state. It turns the game state's quest messages
//! (`ClientWorld::quest_record` from 0x28 and `ClientWorld::quests` from 0x52 / 0x5D / 0x50) into one shared,
//! read-only [`QuestLogState`] for `presentation::Snapshot::quests`. The Quest Log presenter interprets the raw
//! messages through `d2r_ui::quest_log_panel`.
//!
//! Rules (AUTHORED, CPU only):
//! - `None` until the world has a bound difficulty (`ClientWorld::set_difficulty`) and at least one server quest
//!   message or NPC text offer of this game. The values belong to `character` at `difficulty`: one game session.
//! - One `Arc` per change: a new 0x28 record, or a new 0x52 / 0x5D / 0x50 / 0x29 (`QuestStatusState::revision`). Between
//!   changes the cached `Arc` is returned, so the change key (`Arc::as_ptr`) stays the same.
//! - Values are exactly as the server sent them (`d2_gs::quest_record`, `d2_gs::quest_status`).
//!   A 0x5D is never merged into the 0x52 list (module note there).
//! - No state outlives its game: the publisher lives in the play session's `Network` beside its `ClientWorld`.
//! - Order for the Quest Log client rule (ui `QuestLogClient::apply_52 / apply_5d / apply_50`): `events` holds the
//!   kept messages in arrival order with their `seq` (`QuestStatusState::events`). The reader applies the events
//!   after the last `seq` it applied. If the latest 0x52 has left the history, it precedes the retained
//!   events with its original sequence so a reader can distinguish a repeat answer from an old list.
//! - `game_record` is the game's own quest flags from the last 0x29 (`quest_record::parse_game_quest_flags`).
//! - `multiplayer` is `ClientWorld::multiplayer` (the established session mode): `Some(true)` for a realm game,
//!   `None` while the mode is unknown, never guessed.
//! - Quest data request (client 0x40, `QuestViews::request_quest_data`): the server answers every 0x40 with 0x28,
//!   0x50 when it has values, and 0x52. A request is
//!   pending until a 0x52 arrives after it in the ordered feed (`QuestStatusState::events_after`). HOST POLICY:
//!   while one is pending, a further trigger (a quick reopen of the log, a later NPC quest trigger) sends nothing,
//!   because the answer it waits for already brings the same state; after [`QUEST_REQUEST_TIMEOUT_MS`] without a
//!   0x52 a trigger sends again. A write failure releases the request (`request_not_sent`).
//! - Several quest updates in one burst (an NPC interaction: 0x27, 0x29, 0x28; a kill: 0x5D after 0x5D) are all in
//!   `events`, in arrival order, the player's 0x28 included (`QuestEventKind::Record28`). One snapshot can carry
//!   several new events; the reader applies every event after its last `seq`, never only the last per quest.
//! - NPC quest texts (`npc_texts`, `ClientWorld::quest_texts`): the texts the last 0x27 offered, with the string ids
//!   already answered. The panel shows a text by its string id (the D2R string table `id`, installed `vo.json`) and
//!   then asks for `Action::NpcQuestMessage` with the offer number. The world checks it against the current offer
//!   before creating a client 0x31. After a successful write, the same 0x40 dedup governs the follow-up refresh
//!   (D2R parity remains unverified).

use std::sync::Arc;

use d2_gs::quest_record::QuestRecord;
use d2_gs::quest_status::{
    QuestEvent, QuestEventKind, QuestLogStatus, QuestStatusMessage, QuestTextOffer, QuestValues,
};

use crate::world::ClientWorld;

/// HOST POLICY: how long an unanswered quest data request (client 0x40) holds back the next one; the item guards'
/// confirmation time.
pub const QUEST_REQUEST_TIMEOUT_MS: u64 = d2_gs::item_commands::CONFIRM_TIMEOUT_MS;

/// The server's quest values of one game session, for the Quest Log.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuestLogState {
    /// The character the values belong to (logon name).
    pub character: String,
    /// The game's difficulty (0 Normal, 1 Nightmare, 2 Hell); the record and the list are this difficulty's.
    pub difficulty: u8,
    /// The player's quest record (0x28, unit type 6); `None` until sent.
    pub record: Option<QuestRecord>,
    /// The last status list (0x52), indexed by quest record index; `None` until sent.
    pub status: Option<QuestLogStatus>,
    /// The last raw 0x5D per quest id, in ascending id order.
    pub messages: Vec<QuestStatusMessage>,
    /// The last 0x50 of each quest id, ascending, raw.
    pub values: Vec<QuestValues>,
    /// The game's quest flags (last 0x29); `None` until sent.
    pub game_record: Option<QuestRecord>,
    /// The bounded protocol history in arrival order, prefixed by the latest 0x52 only if evicted.
    /// Only the suffix starting at first_seq is guaranteed contiguous.
    pub events: Vec<QuestEvent>,
    /// First sequence in the contiguous history (`QuestStatusState::first_seq`); `None` before the first message.
    pub first_seq: Option<u64>,
    /// Single (`false`) or multiplayer (`true`) game, from the established session mode; `None` when unknown.
    pub multiplayer: Option<bool>,
    /// The quest texts of the last NPC 0x27 and the ones already answered (`ClientWorld::quest_texts`); `None` when no
    /// dialog offers texts.
    pub npc_texts: Option<QuestTextOffer>,
    /// `QuestStatusState::revision` at publish.
    pub revision: u32,
}

/// The game state owner's quest log view, one per change.
#[derive(Default)]
pub struct QuestViews {
    cache: Option<Arc<QuestLogState>>,
    /// Pending 0x40: difficulty, the feed's last sequence at sending, and deadline.
    request: Option<(Option<u8>, u64, u64)>,
}

impl QuestViews {
    /// The published quest state of `world` (module rules); `None` while there is nothing confirmed.
    pub fn publish(&mut self, world: &ClientWorld) -> Option<Arc<QuestLogState>> {
        let quests = &world.quests;
        let npc_texts = world.quest_texts.offer();
        let empty = world.quest_record.is_none() && quests.last_seq() == 0 && npc_texts.is_none();
        let Some(difficulty) = world.quest_difficulty().filter(|_| !empty) else {
            self.cache = None;
            return None;
        };
        if let Some(view) = &self.cache
            && view.revision == quests.revision()
            && view.difficulty == difficulty
            && view.record == world.quest_record
            && view.character == world.character()
            && view.multiplayer == world.multiplayer()
            && view.npc_texts.as_ref() == npc_texts
        {
            return Some(view.clone());
        }
        // The per-chain summaries carry no sequence. Only the latest list can be placed exactly
        // before the retained events, even when its payload repeats an earlier answer.
        let first_seq = quests.first_seq();
        let seq = quests.last_log_status_seq();
        let baseline = quests
            .log_status()
            .filter(|_| first_seq.is_some_and(|first| seq < first))
            .map(|&status| QuestEvent { seq, kind: QuestEventKind::Status52(status) });
        let view = Arc::new(QuestLogState {
            character: world.character().to_owned(),
            difficulty,
            record: world.quest_record.clone(),
            status: quests.log_status().copied(),
            messages: quests.messages().copied().collect(),
            values: quests.values().copied().collect(),
            game_record: quests.game_flags().cloned(),
            events: baseline.into_iter().chain(quests.events().cloned()).collect(),
            first_seq,
            multiplayer: world.multiplayer(),
            npc_texts: npc_texts.cloned(),
            revision: quests.revision(),
        });
        self.cache = Some(view.clone());
        Some(view)
    }

    /// A quest data trigger (the Quest Log's open edge, `Action::RequestQuestData`). `true`: write client 0x40 now
    /// (and call [`Self::request_not_sent`] if the write fails); `false`: an earlier 0x40 is still unanswered (module
    /// rules), nothing is sent.
    pub fn request_quest_data(&mut self, world: &ClientWorld, now_ms: u64) -> bool {
        let difficulty = world.quest_difficulty();
        if let Some((requested_difficulty, after, deadline)) = self.request
            && requested_difficulty == difficulty
            && world.quests.last_log_status_seq() <= after
            && now_ms < deadline
        {
            return false;
        }
        self.request = Some((difficulty, world.quests.last_seq(), now_ms.saturating_add(QUEST_REQUEST_TIMEOUT_MS)));
        true
    }

    /// The 0x40 of the last `true` could not be written: nothing is pending.
    pub fn request_not_sent(&mut self) {
        self.request = None;
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic 0x28 / 0x52 / 0x5D messages without game data.
    use super::*;
    use d2_gs::d2gs::{WorldEvent, decode_world};
    use d2_gs::quest_status::{QUEST_EVENT_HISTORY, QuestMessage, QuestMessageRefused};
    use d2_gs::quest_record::QuestInfo;

    fn record(den_of_evil: u8) -> WorldEvent {
        let mut p = vec![0x28, 6, 0, 0, 0, 0, 0];
        p.extend_from_slice(&[0u8; 96]);
        p[7 + 2] = den_of_evil;
        WorldEvent::QuestInfo(QuestInfo::parse(&p).unwrap())
    }

    #[test]
    fn publishes_one_view_per_change_of_this_game_and_difficulty() {
        let mut v = QuestViews::default();
        let mut world = ClientWorld::new("Sage");
        world.apply(&record(1));
        assert_eq!(v.publish(&world), None, "difficulty not bound");
        world.set_difficulty(0);
        let a = v.publish(&world).unwrap();
        assert_eq!((a.character.as_str(), a.difficulty, a.record.as_ref().and_then(|r| r.word(1)), a.status, a.revision), ("Sage", 0, Some(1), None, 1));
        assert!(Arc::ptr_eq(&a, &v.publish(&world).unwrap()), "no change: same Arc, the change key holds");
        world.apply(&record(5));
        let b = v.publish(&world).unwrap();
        assert_eq!(b.record.as_ref().and_then(|r| r.word(1)), Some(5), "a new 0x28 republishes");
        let mut list = [0u8; 42];
        list[0] = 0x52;
        list[1 + 1] = 2;
        world.apply(&WorldEvent::QuestLogStatus(QuestLogStatus::parse(&list).unwrap()));
        world.apply(&WorldEvent::QuestStatus(QuestStatusMessage::parse(&[0x5D, 4, 1, 0, 0, 0]).unwrap()));
        let c = v.publish(&world).unwrap();
        assert_eq!((c.status.and_then(|s| s.get(1)), c.messages.len(), c.revision), (Some(2), 1, 4));
        // 0x29 (the game's flags, Den of Evil flag 13 = completed by someone in this game) republishes, in order.
        let mut flags = vec![0u8; 97];
        flags[0] = 0x29;
        flags[1 + 3] = 0x20;
        world.apply(&WorldEvent::GameQuestFlags(d2_gs::quest_record::parse_game_quest_flags(&flags).unwrap()));
        let d = v.publish(&world).unwrap();
        assert_eq!((d.game_record.as_ref().and_then(|g| g.flag(1, 13)), d.revision, d.first_seq), (Some(true), 5, Some(1)));
        let kinds: Vec<_> = d
            .events
            .iter()
            .map(|e| match e.kind {
                d2_gs::quest_status::QuestEventKind::Status52(_) => (e.seq, 0x52),
                d2_gs::quest_status::QuestEventKind::Status5D(_) => (e.seq, 0x5D),
                d2_gs::quest_status::QuestEventKind::Values50(_) => (e.seq, 0x50),
                d2_gs::quest_status::QuestEventKind::GameFlags29(_) => (e.seq, 0x29),
                d2_gs::quest_status::QuestEventKind::Record28(_) => (e.seq, 0x28),
            })
            .collect();
        assert_eq!(kinds, [(1, 0x28), (2, 0x28), (3, 0x52), (4, 0x5D), (5, 0x29)]);
        assert_eq!(d.multiplayer, None, "no session mode: the game type stays unknown");
        world.set_session_mode(crate::world::SessionMode::RealmGame);
        let e = v.publish(&world).unwrap();
        assert!(!Arc::ptr_eq(&d, &e) && e.multiplayer == Some(true), "the established realm session republishes");
        world.set_difficulty(1);
        assert_eq!(v.publish(&world), None, "another difficulty: nothing of the old one");
        assert_eq!(v.publish(&ClientWorld::new("Sage")), None, "new game");
    }

    /// Client 0x40 dedup against the ordered feed: one request per answer (0x28, 0x50, 0x52), a reopen before the
    /// 0x52 sends nothing, the 0x52 releases it, a write failure and the timeout release it too.
    #[test]
    fn quest_data_requests_wait_for_their_0x52_answer() {
        let mut v = QuestViews::default();
        let mut world = ClientWorld::new("Sage");
        world.set_difficulty(0);
        let mut list = [0u8; 42];
        list[0] = 0x52;
        let answer_52 = WorldEvent::QuestLogStatus(QuestLogStatus::parse(&list).unwrap());
        let mut values = vec![0x50, 1, 0];
        values.extend_from_slice(&[4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let answer_50 = WorldEvent::QuestValues(QuestValues::parse(&values).unwrap());

        assert!(v.request_quest_data(&world, 0), "the first open asks");
        assert!(!v.request_quest_data(&world, 10), "a reopen before the answer: deduplicated");
        world.apply(&record(1));
        world.apply(&answer_50);
        assert!(!v.request_quest_data(&world, 20), "0x28 and 0x50 are not the end of the answer");
        world.apply(&answer_52);
        assert!(v.request_quest_data(&world, 30), "the 0x52 answered it: the next open asks again");
        // An unrelated 0x5D (the cycler in the quest's act) does not answer the new request.
        world.apply(&WorldEvent::QuestStatus(QuestStatusMessage::parse(&[0x5D, 1, 0x20, 2, 3, 0]).unwrap()));
        assert!(!v.request_quest_data(&world, 40));
        assert!(v.request_quest_data(&world, 30 + QUEST_REQUEST_TIMEOUT_MS), "no answer in time: ask again");
        v.request_not_sent();
        assert!(v.request_quest_data(&world, 31 + QUEST_REQUEST_TIMEOUT_MS), "a failed write leaves nothing pending");
    }

    /// A synthetic NPC interaction (0x27, 0x29, 0x28) offers Akara's Den of Evil intro (64).
    /// Displaying it sends one 0x31 and one 0x40. Reopening before 0x52 sends no second request.
    /// One snapshot preserves event order within the frame. The GUID is a placeholder.
    #[test]
    fn an_npc_quest_text_answers_once_and_asks_once_for_the_quest_data() {
        use d2_gs::npc_menu::{NpcInfo, UNIT_MONSTER};
        let mut v = QuestViews::default();
        let mut world = ClientWorld::new("Sage");
        world.set_difficulty(0);
        world.set_session_mode(crate::world::SessionMode::RealmGame);
        let akara = 31;
        let intro = NpcInfo { unit_type: UNIT_MONSTER, guid: akara, count: 1, messages: [(0, 64), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0)] };
        let mut flags = vec![0u8; 97];
        flags[0] = 0x29;
        world.apply(&WorldEvent::NpcInfo(intro));
        world.apply(&WorldEvent::GameQuestFlags(d2_gs::quest_record::parse_game_quest_flags(&flags).unwrap()));
        world.apply(&record(0));
        let a = v.publish(&world).unwrap();
        let offer = a.npc_texts.as_ref().unwrap();
        assert_eq!((offer.unit, offer.texts.iter().map(|t| (t.menu, t.string_id)).collect::<Vec<_>>(), a.multiplayer), (akara, vec![(0, 64)], Some(true)));
        assert_eq!(a.events.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2], "0x29 then 0x28, one snapshot");

        assert_eq!(world.quest_texts.confirm(akara, offer.offer, 65), Err(QuestMessageRefused::NotOffered(65)));
        assert_eq!(world.quest_texts.confirm(akara, offer.offer, 64), Ok(QuestMessage { npc: akara, message: 64 }));
        assert!(v.request_quest_data(&world, 0), "refresh after writing the 0x31");
        assert_eq!(world.quest_texts.confirm(akara, offer.offer, 64), Err(QuestMessageRefused::AlreadySent(64)));
        let b = v.publish(&world).unwrap();
        assert!(!Arc::ptr_eq(&a, &b) && b.npc_texts.as_ref().is_some_and(|o| o.answered == [64]), "the answered text republishes");
        assert!(!v.request_quest_data(&world, 10), "the Quest Log opened before the 0x52: no second 0x40");

        // The server's answers in one burst: the activation speeches (0x27, 0x29), the cycler (0x5D twice), then the
        // 0x40 answer (0x28, 0x52). One snapshot, every event in order.
        let after = QuestViews::default().publish(&world).map(|s| s.events.last().map(|e| e.seq)).unwrap();
        let speeches = NpcInfo { unit_type: UNIT_MONSTER, guid: akara, count: 1, messages: [(2, 65), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0)] };
        world.apply(&WorldEvent::NpcInfo(speeches));
        world.apply(&WorldEvent::GameQuestFlags(d2_gs::quest_record::parse_game_quest_flags(&flags).unwrap()));
        world.apply(&WorldEvent::QuestStatus(QuestStatusMessage::parse(&[0x5D, 1, 0x20, 2, 5, 0]).unwrap()));
        world.apply(&WorldEvent::QuestStatus(QuestStatusMessage::parse(&[0x5D, 1, 0x20, 2, 4, 0]).unwrap()));
        world.apply(&record(4));
        let mut list = [0u8; 42];
        list[0] = 0x52;
        list[1 + 1] = 2;
        world.apply(&WorldEvent::QuestLogStatus(QuestLogStatus::parse(&list).unwrap()));
        let c = v.publish(&world).unwrap();
        let burst: Vec<_> = c
            .events
            .iter()
            .filter(|e| Some(e.seq) > after)
            .map(|e| match &e.kind {
                QuestEventKind::GameFlags29(_) => (0x29, 0),
                QuestEventKind::Status5D(m) => (0x5D, m.count),
                QuestEventKind::Record28(r) => (0x28, r.word(1).unwrap()),
                QuestEventKind::Status52(s) => (0x52, u16::from(s.get(1).unwrap())),
                QuestEventKind::Values50(_) => (0x50, 0),
            })
            .collect();
        assert_eq!(burst, [(0x29, 0), (0x5D, 5), (0x5D, 4), (0x28, 4), (0x52, 2)], "both counts, in order");
        assert_eq!(c.messages.len(), 1, "the per-quest summary keeps only the last count");
        assert_eq!(c.npc_texts.as_ref().map(|o| (o.offer, o.answered.len())), Some((2, 0)), "the new 0x27 is a new offer");
        assert!(v.request_quest_data(&world, 20), "the 0x52 answered the 0x40: the next trigger asks again");
    }

    #[test]
    fn decoded_npc_follow_up_requires_the_current_offer_and_waits_for_server_progress() {
        use d2_gs::npc_menu::{NPC_INFO_MESSAGES, NpcInfo, UNIT_MONSTER};

        fn apply_offer(world: &mut ClientWorld, rows: &[(u8, u16)]) {
            let mut messages = [(0, 0); NPC_INFO_MESSAGES];
            messages[..rows.len()].copy_from_slice(rows);
            let bytes = NpcInfo { unit_type: UNIT_MONSTER, guid: 31, count: rows.len() as u8, messages }.encode();
            let (event, consumed) = decode_world(&bytes).unwrap().unwrap();
            assert_eq!(consumed, bytes.len());
            assert!(matches!(event, WorldEvent::NpcInfo(_)));
            world.apply(&event);
        }

        let mut world = ClientWorld::new("Sage");
        world.set_difficulty(0);
        let mut view = QuestViews::default();
        // Synthetic 0x27 frames. A repeated 64 and a kind-1 row are boundary probes.
        apply_offer(&mut world, &[(0, 64)]);
        let opening = view.publish(&world).unwrap();
        let first = opening.npc_texts.as_ref().unwrap().offer;
        assert!(opening.record.is_none() && opening.events.is_empty());
        assert_eq!(world.quest_texts.confirm(31, first, 64).unwrap().encode(), [0x31, 31, 0, 0, 0, 64, 0, 0, 0]);
        assert!(view.request_quest_data(&world, 0));
        assert!(view.publish(&world).unwrap().record.is_none());

        apply_offer(&mut world, &[(0, 64), (1, 66), (2, 65)]);
        let follow_up = view.publish(&world).unwrap();
        let second = follow_up.npc_texts.as_ref().unwrap().offer;
        assert_ne!(first, second);
        assert_eq!(world.quest_texts.confirm(31, first, 64), Err(QuestMessageRefused::StaleOffer { current: second }));
        assert_eq!(world.quest_texts.confirm(31, second, 66), Err(QuestMessageRefused::UnsupportedMenu(66)));
        assert_eq!(world.quest_texts.confirm(31, second, 65).unwrap().encode(), [0x31, 31, 0, 0, 0, 65, 0, 0, 0]);
        assert_eq!(world.quest_texts.confirm(31, second, 65), Err(QuestMessageRefused::AlreadySent(65)));
        assert!(!view.request_quest_data(&world, 1));

        let mut flags = [0u8; 97];
        flags[0] = 0x29;
        flags[4] = 0x20;
        let mut player = [0u8; 103];
        player[..2].copy_from_slice(&[0x28, 6]);
        player[9] = 4;
        let mut list = [0u8; 42];
        list[..3].copy_from_slice(&[0x52, 0, 2]);
        let frames = [&flags[..], &player[..], &[0x5D, 1, 0x20, 2, 4, 0], &list[..]];
        let stream = frames.concat();
        let mut rest = &stream[..];
        while !rest.is_empty() {
            let (event, consumed) = decode_world(rest).unwrap().unwrap();
            world.apply(&event);
            rest = &rest[consumed..];
        }
        let progressed = view.publish(&world).unwrap();
        assert_eq!(progressed.record.as_ref().and_then(|r| r.word(1)), Some(4));
        assert_eq!(progressed.game_record.as_ref().and_then(|r| r.flag(1, 13)), Some(true));
        assert_eq!(progressed.events.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert!(matches!(progressed.events[0].kind, QuestEventKind::GameFlags29(_)));
        assert!(matches!(progressed.events[1].kind, QuestEventKind::Record28(_)));
        assert!(matches!(progressed.events[2].kind, QuestEventKind::Status5D(_)));
        assert!(matches!(progressed.events[3].kind, QuestEventKind::Status52(_)));

        let (event, _) = decode_world(&[0x0A, UNIT_MONSTER, 31, 0, 0, 0]).unwrap().unwrap();
        world.apply(&event);
        assert!(view.publish(&world).unwrap().npc_texts.is_none());
        assert_eq!(world.quest_texts.confirm(31, second, 64), Err(QuestMessageRefused::NoOffer));
        assert!(view.request_quest_data(&world, 2));
    }

    #[test]
    fn quest_refresh_observes_an_evicted_answer_and_resets_for_a_new_difficulty() {
        let mut world = ClientWorld::new("Sage");
        world.set_difficulty(0);
        let mut view = QuestViews::default();
        assert!(view.request_quest_data(&world, 0));
        world.apply(&WorldEvent::QuestLogStatus(QuestLogStatus { status: [0; 41] }));
        for _ in 0..QUEST_EVENT_HISTORY {
            world.apply(&record(4));
        }
        assert_eq!(world.quests.first_seq(), Some(2));
        let snapshot = view.publish(&world).unwrap();
        assert_eq!(snapshot.first_seq, Some(2));
        assert_eq!(snapshot.events.len(), QUEST_EVENT_HISTORY + 1);
        assert_eq!(snapshot.events[0].seq, 1);
        assert!(matches!(snapshot.events[0].kind, QuestEventKind::Status52(_)));
        assert_eq!(snapshot.events[1].seq, 2);
        assert!(view.request_quest_data(&world, 1));
        assert!(!view.request_quest_data(&world, 2));
        world.set_difficulty(1);
        assert!(view.request_quest_data(&world, 3));
    }
}
