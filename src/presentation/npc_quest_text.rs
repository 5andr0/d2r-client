//! The ordinary type-0 NPC quest speech, scoped to one
//! accepted menu and one drawn offer, and the check that it reached the screen before its client 0x31 is requested.
//!
//! Acknowledge a type-0 text from the NPC's 0x27 offer with 0x31 after it appears. D2R timing is unconfirmed.
//!
//! - [`QuestLine::from_snapshot`]: the first unanswered line in presentation order for the accepted actor
//!   of the open ordinary menu (no Talk state, no revive wait, monster unit).
//! - The window draws the line on the existing speech panel (`NpcMenuPresenter::draw_quest`) and, after
//!   `queue.present`, asks once for its 0x31 when [`QuestTextFrame::visible`] finds clipped glyph ink with no later
//!   non-transparent quad over it. The check is conservative: another widget over the caption defers the request.
//! - Show the first type-0 text immediately. A free world click advances to the next unhandled text in this
//!   interaction. After the last text, close the interaction. The click never moves the hero.
//!   A click on the speaking NPC also advances here, unlike the classic interaction.
//! - Type-2 texts, automatic advancement at scroll end and the 0x7B/0x7D to 0x7E sequence remain unsupported.
//!   Audio Only draws no text and therefore requests nothing.

use d2r_ui::draw::{DrawList, Rect, Tex};

use super::Snapshot;
use crate::monster_view::ActorKey;

/// One offered quest line of one accepted menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct QuestLine {
    pub actor: ActorKey,
    /// The server open of the menu (`NpcMenuView::opened`).
    pub opened: u32,
    /// The 0x27 offer serial (`QuestTextOffer::offer`).
    pub offer: u32,
    /// The string id (installed `vo.json` `id`).
    pub text: u16,
}

impl QuestLine {
    pub fn from_snapshot(snapshot: &Snapshot) -> Option<Self> {
        Self::offered(snapshot).into_iter().find_map(|(line, answered)| (!answered).then_some(line))
    }

    /// ui: every distinct type-0 row in presentation order, with whether its 0x31 was already confirmed
    /// (`QuestTextOffer::answered`), under the same menu/actor/offer conditions as [`Self::from_snapshot`]. The
    /// presenter holds the shown line after its 0x31 and advances through the rest (`NpcMenuPresenter::draw_quest`).
    pub fn offered(snapshot: &Snapshot) -> Vec<(Self, bool)> {
        let Some(actor) = snapshot.npc_quest_actor else { return Vec::new() };
        let Some(menu) = snapshot.npc_menu.as_deref() else { return Vec::new() };
        let Some(offer) = snapshot.quests.as_ref().and_then(|q| q.npc_texts.as_ref()) else { return Vec::new() };
        if menu.npc != actor.id.0 || menu.talk.is_some() || menu.revive_waiting
            || offer.unit_type != d2_gs::npc_menu::UNIT_MONSTER || offer.unit != menu.npc
        {
            return Vec::new();
        }
        let mut out: Vec<(Self, bool)> = Vec::new();
        for row in offer.texts.iter().filter(|row| row.menu == 0) {
            if out.iter().all(|(l, _)| l.text != row.string_id) {
                let line = Self { actor, opened: menu.opened, offer: offer.offer, text: row.string_id };
                out.push((line, offer.answered.contains(&row.string_id)));
            }
        }
        // Akara greets the Sorceress before introducing the Den. Keep all other speech in offer order.
        const SORCERESS_INTRO: u16 = 12;
        const DEN_INIT: u16 = 64;
        if menu.class == crate::wire::npc_rows::AKARA_CLASS
            && let [(first, _), (second, _)] = out.as_slice()
            && (first.text, second.text) == (DEN_INIT, SORCERESS_INTRO)
        {
            out.swap(0, 1);
        }
        out
    }

    /// Whether `line` is still one of the offered type-0 rows of the newest snapshot.
    pub fn is_offered(snapshot: &Snapshot, line: Self) -> bool {
        Self::offered(snapshot).iter().any(|(l, _)| *l == line)
    }
}

/// This frame's drawn quest line, with its exact span in the finished draw list.
pub struct QuestTextFrame {
    pub line: QuestLine,
    pub quads: std::ops::Range<usize>,
}

impl QuestTextFrame {
    /// Whether some glyph of the span has ink inside `viewport` and no later non-transparent quad covers any inked
    /// glyph.
    pub fn visible(&self, list: &DrawList, viewport: Rect) -> bool {
        let Some(glyphs) = list.quads.get(self.quads.clone()) else { return false };
        let mut has_ink = false;
        let above = &list.quads[self.quads.end..];
        for glyph in glyphs.iter().filter(|q| matches!(q.tex, Tex::Glyphs) && q.tint[3] > 0.) {
            let [x, y, w, h] = glyph.dst;
            let ink = Rect::new(x, y, w, h).intersect(&viewport);
            if ink.w <= 0. || ink.h <= 0. {
                continue;
            }
            has_ink = true;
            if above.iter().filter(|q| q.tint[3] > 0.).any(|q| {
                let [x, y, w, h] = q.dst;
                let overlap = ink.intersect(&Rect::new(x, y, w, h));
                overlap.w > 0. && overlap.h > 0.
            }) {
                return false;
            }
        }
        has_ink
    }
}

#[cfg(test)]
mod tests {
    //! AUTHORED quads and snapshots (no game data).
    use super::*;
    use crate::presentation::{Action, npc_menu::NpcMenuPresenter, quest::QuestPresenter};
    use d2r_ui::draw::Quad;
    use d2_gs::monsters::ServerUnitId;
    use d2_gs::npc_menu::{NPC_INFO_MESSAGES, NpcInfo, UNIT_MONSTER};
    use d2_gs::quest_status::{QuestText, QuestTextOffer, QuestTextState};
    use std::sync::Arc;

    fn quad(tex: Tex, dst: [f32; 4], alpha: f32) -> Quad {
        Quad { tex, src: [0.; 4], dst, tint: [1., 1., 1., alpha], hsv: None }
    }

    #[test]
    fn clientitems_quest_text_counts_only_uncovered_glyph_ink() {
        let view = Rect::new(0., 0., 100., 100.);
        let mut list = DrawList::default();
        list.quads.push(quad(Tex::White, [0., 0., 100., 100.], 1.)); // the panel under the text
        list.quads.push(quad(Tex::Glyphs, [10., 10., 8., 12.], 1.));
        list.quads.push(quad(Tex::Glyphs, [20., 10., 8., 12.], 1.));
        let frame = QuestTextFrame { line: line(), quads: 1..3 };
        assert!(frame.visible(&list, view));
        assert!(!QuestTextFrame { line: line(), quads: 1..9 }.visible(&list, view), "a span outside the list");
        list.quads.push(quad(Tex::White, [60., 60., 10., 10.], 1.));
        assert!(frame.visible(&list, view), "a later quad beside the text");
        list.quads.push(quad(Tex::White, [22., 12., 2., 2.], 0.));
        assert!(frame.visible(&list, view), "a transparent quad over it");
        list.quads.push(quad(Tex::White, [22., 12., 2., 2.], 1.));
        assert!(!frame.visible(&list, view), "a later opaque quad over one glyph");
        list.quads.truncate(3);
        assert!(!frame.visible(&list, Rect::new(50., 50., 10., 10.)), "clipped out");
        list.quads[1].tint[3] = 0.;
        list.quads[2].tint[3] = 0.;
        assert!(!frame.visible(&list, view), "no ink");
    }

    fn line() -> QuestLine {
        QuestLine { actor: ActorKey { id: ServerUnitId(6), spawn: 2 }, opened: 3, offer: 1, text: 11 }
    }

    fn menu(npc: u32, opened: u32) -> crate::npc_menu_view::NpcMenuView {
        crate::npc_menu_view::NpcMenuView {
            npc, class: 148, title: None, opened, talk_changes: 0, rows: Vec::new(), revive_quote: None,
            revive_waiting: false, revive_ticket: None, talk: None, close_deferrals: 0, respec_at: None,
            identify_cost: None,
        }
    }

    fn quests(npc_texts: QuestTextOffer) -> Arc<crate::quest_view::QuestLogState> {
        Arc::new(crate::quest_view::QuestLogState {
            character: String::new(), difficulty: 0, record: None, status: None, messages: Vec::new(), values: Vec::new(),
            game_record: None, events: Vec::new(), first_seq: None, multiplayer: None, npc_texts: Some(npc_texts), revision: 0,
        })
    }

    fn info(rows: &[(u8, u16)]) -> NpcInfo {
        let mut messages = [(0, 0); NPC_INFO_MESSAGES];
        messages[..rows.len()].copy_from_slice(rows);
        NpcInfo { unit_type: UNIT_MONSTER, guid: 6, count: rows.len() as u8, messages }
    }

    fn speech(class: u16, rows: &[(u8, u16)]) -> (Snapshot, QuestTextState) {
        let mut state = QuestTextState::new();
        state.on_npc_info(&info(rows));
        let mut view = menu(6, 3);
        view.class = class;
        let snapshot = Snapshot {
            npc_quest_actor: Some(line().actor),
            npc_menu: Some(Arc::new(view)),
            quests: Some(quests(state.offer().unwrap().clone())),
            ..Default::default()
        };
        (snapshot, state)
    }

    #[test]
    fn akara_greeting_precedes_den_only_for_the_sorceress_pair() {
        let ids = |class, rows: &[(u8, u16)]| QuestLine::offered(&speech(class, rows).0)
            .into_iter().map(|(line, _)| line.text).collect::<Vec<_>>();
        assert_eq!(ids(148, &[(0, 64), (0, 12)]), [12, 64]);
        assert_eq!(ids(148, &[(0, 12), (0, 64)]), [12, 64]);
        assert_eq!(ids(148, &[(0, 64), (2, 65), (0, 12), (0, 64)]), [12, 64]);
        assert_eq!(ids(148, &[(0, 64), (2, 12)]), [64]);
        assert_eq!(ids(148, &[(0, 64), (0, 11)]), [64, 11]);
        assert_eq!(ids(148, &[(0, 64), (0, 12), (0, 76)]), [64, 12, 76]);
        assert_eq!(ids(150, &[(0, 64), (0, 12)]), [64, 12]);
    }

    #[test]
    fn akara_greeting_advance_holds_den_until_one_final_cancel() {
        let (mut snapshot, mut state) = speech(148, &[(0, 64), (0, 12)]);
        let view = snapshot.npc_menu.as_deref();
        let mut menu = NpcMenuPresenter::default();
        let mut quest = QuestPresenter::default();
        menu.follow(view);
        let greeting = QuestLine { text: 12, ..line() };
        let den = QuestLine { text: 64, ..line() };
        for shown in [greeting, den] {
            assert_eq!(QuestLine::from_snapshot(&snapshot), Some(shown));
            assert_eq!(menu.current_quest_for_test(&QuestLine::offered(&snapshot)), Some(shown));
            assert!(menu.quest_shown() && menu.may_publish_quest(shown));
            quest.update(snapshot.quests.as_ref(), false, 0);
            let action = Action::NpcQuestMessage { npc: 6, offer: 1, message: shown.text };
            assert_eq!(quest.quest_text_shown(6, shown.text), Some(action));
            assert_eq!(quest.take_quest_messages(), [action]);
            menu.quest_published(shown);
            assert!(!menu.may_publish_quest(shown));

            let message = state.confirm(shown.actor.id.0, shown.offer, shown.text).unwrap();
            assert_eq!(message.encode(), [0x31, 6, 0, 0, 0, shown.text as u8, 0, 0, 0]);
            assert_eq!(state.offer().unwrap().texts[0].string_id, 64, "the server offer stays in wire order");
            snapshot.quests = Some(quests(state.offer().unwrap().clone()));
            assert_eq!(menu.current_quest_for_test(&QuestLine::offered(&snapshot)), Some(shown));
            if shown == greeting {
                assert!(menu.advance_quest(view));
                assert!(menu.is_open() && menu.take_requests().is_empty());
            }
        }
        // A replacement may omit Den and repeat the finished greeting. Neither changes the held line.
        state.on_npc_info(&info(&[(2, 65), (0, 12)]));
        snapshot.quests = Some(quests(state.offer().unwrap().clone()));
        assert!(!QuestLine::is_offered(&snapshot, den));
        assert_eq!(menu.current_quest_for_test(&QuestLine::offered(&snapshot)), Some(den));
        assert!(!menu.advance_quest(view));
        menu.follow(view);
        assert!(!menu.quest_shown() && !menu.is_open());
        assert!(!menu.advance_quest(view));
        assert_eq!(menu.take_requests(), [Action::NpcMenuCancel { npc: 6, opened: 3 }]);
    }

    #[test]
    fn cancelling_akara_greeting_does_not_advance_to_den() {
        let (snapshot, _) = speech(148, &[(0, 64), (0, 12)]);
        let view = snapshot.npc_menu.as_deref();
        let mut menu = NpcMenuPresenter::default();
        menu.follow(view);
        assert_eq!(menu.current_quest_for_test(&QuestLine::offered(&snapshot)), Some(QuestLine { text: 12, ..line() }));
        menu.cancel(view);
        menu.follow(view);
        assert!(!menu.is_open() && !menu.quest_shown());
        assert!(!menu.advance_quest(view));
        assert_eq!(menu.take_requests(), [Action::NpcMenuCancel { npc: 6, opened: 3 }]);
    }

    #[test]
    fn akara_single_reward_closes_once_and_a_topic_alone_stays_open() {
        for (kind, text) in [(0, 76), (2, 65)] {
            let (snapshot, _) = speech(148, &[(kind, text)]);
            let view = snapshot.npc_menu.as_deref();
            let mut menu = NpcMenuPresenter::default();
            menu.follow(view);
            let held = menu.current_quest_for_test(&QuestLine::offered(&snapshot));
            assert_eq!(held, (kind == 0).then_some(QuestLine { text, ..line() }));
            assert!(!menu.advance_quest(view));
            menu.follow(view);
            assert!(!menu.advance_quest(view));
            assert_eq!(menu.is_open(), kind == 2);
            if kind == 0 {
                assert_eq!(menu.take_requests(), [Action::NpcMenuCancel { npc: 6, opened: 3 }]);
            } else {
                assert!(menu.take_requests().is_empty());
            }
        }
    }

    #[test]
    fn clientitems_quest_line_needs_the_accepted_actor_and_its_offer() {
        let actor = ActorKey { id: ServerUnitId(6), spawn: 2 };
        let offer = QuestTextOffer {
            unit_type: 1, unit: 6, offer: 1,
            texts: vec![QuestText { menu: 2, string_id: 9 }, QuestText { menu: 0, string_id: 11 }],
            answered: Vec::new(),
        };
        let mut snapshot = Snapshot {
            npc_quest_actor: Some(actor),
            npc_menu: Some(Arc::new(menu(6, 3))),
            quests: Some(quests(offer.clone())),
            ..Default::default()
        };
        assert_eq!(QuestLine::from_snapshot(&snapshot), Some(line()), "the first type-0 row");
        let mut answered = offer.clone();
        answered.answered.push(11);
        let with = |snapshot: &Snapshot, offer: QuestTextOffer| Snapshot {
            quests: Some(quests(offer)),
            ..snapshot.clone()
        };
        assert_eq!(QuestLine::from_snapshot(&with(&snapshot, answered.clone())), None, "already answered");
        // ui: the offered list keeps the answered row (the presenter holds it until it is put away).
        let mut two = offer.clone();
        two.texts.push(QuestText { menu: 0, string_id: 12 });
        two.answered.push(11);
        let offered = QuestLine::offered(&with(&snapshot, two));
        assert_eq!(offered, vec![(line(), true), (QuestLine { text: 12, ..line() }, false)]);
        assert!(QuestLine::is_offered(&with(&snapshot, answered), line()));
        assert_eq!(QuestLine::from_snapshot(&with(&snapshot, QuestTextOffer { unit: 7, ..offer.clone() })), None, "another NPC's offer");
        assert_eq!(QuestLine::from_snapshot(&with(&snapshot, QuestTextOffer { unit_type: 0, ..offer.clone() })), None);
        snapshot.npc_quest_actor = Some(ActorKey { id: ServerUnitId(7), spawn: 2 });
        assert_eq!(QuestLine::from_snapshot(&snapshot), None, "the menu is not the accepted actor's");
        snapshot.npc_quest_actor = None;
        assert_eq!(QuestLine::from_snapshot(&snapshot), None, "no accepted actor");
    }
}
