//! The waypoint list shows the shared `d2r_ui::waypoints_panel` while the
//! snapshot carries a server-opened waypoint menu ([`super::WaypointView`]), and turns its events into local state.
//! Its travel and close go to the game state owner as [`super::Action`]s (`take_request`), which checks them against
//! its open menu (`d2_gs::waypoints::WaypointGuard`) and sends client 0x49.
//!
//! Rules:
//! - Open state comes only from the snapshot (the game state owner's framed 0x63, `WaypointMenuMessage`, D2R parity a
//!   HYPOTHESIS). No key opens it (no waypoint command id in the key table). The view carries the server's own
//!   fields (object, the 8 history words) and the level the world confirms for the player; the states come from
//!   `waypoints_panel::states_from_menu` with this window's installed `levels.txt`: Unlocked only with the server bit
//!   set, Current only for an activated waypoint of the confirmed level, numbers past the history `Unknown` (not
//!   clickable). Only confirmed D2R area IDs can mark destinations. A marker never changes a history bit.
//! - The panel opens on the tab of the Current destination (`WaypointsPanel::open_at`, ui HYPOTHESIS).
//! - It takes the left panel's place (`$LeftPanelRect`). Opening it closes the character panel, the quest log, the
//!   stash (a local close) and the hireling panel, and each of those closes it when it opens (HYPOTHESIS).
//! - Close button, Esc, Clear Screen (key file id 38, Space; closing panels is a HYPOTHESIS from the public control
//!   guides) or another left panel dismiss the shown open and ask for [`super::Action::WaypointClose`].
//!   A complete close writes 0x49 with level 0. A clean local write deferral
//!   can restore the same accepted open for a fresh action once it would no longer displace another panel.
//! - As in retail, opening another panel on either side closes the waypoint list immediately. A free left click
//!   on the map closes the list and still moves the player there. Both actions send 0x49 with level 0.
//!   `D2R_WAYPOINT_CLOSE=0` keeps only the left-place rule above.
//! - The drop gold dialog blocks it.
//! - `Choose { waypoint, level_id }` of an `Unlocked` entry of the current open asks for
//!   [`super::Action::WaypointTravel`] (client 0x49 {object, level}). The list stays open until the owner sends it
//!   and the snapshot drops the menu; a refused travel (busy, stale, already there) leaves the list as it is.

use d2r_ui::assets::Assets;
use d2r_ui::draw::Rect;
use d2r_ui::ui::{Id, Ui};
use d2r_ui::waypoints_panel::{
    self as wp, Destinations, Variant, WaypointMenuMessage, WaypointNames, WaypointState, WaypointsAction, WaypointsLayout, WaypointsPanel,
    WaypointsView,
};

use super::{side_panel_input::PanelPress, WaypointView};

/// The window's waypoint state (module note).
#[derive(Default)]
pub struct WaypointPresenter {
    /// None: the installed layout, levels.txt or the names could not be read (logged); the list stays closed.
    layout: Option<WaypointsLayout>,
    destinations: Option<Destinations>,
    names: Option<WaypointNames>,
    panel: WaypointsPanel,
    press: PanelPress,
    active_pointer: Option<Id>,
    modal_blocked: bool,
    /// The view the user dismissed, retained until the send resolves or a different menu replaces it.
    dismissed: Option<WaypointView>,
    /// The states of the shown menu (by waypoint number).
    states: Vec<WaypointState>,
    /// Indexed by installed Waypoint, independent of availability and the selected tab.
    terror: Vec<bool>,
    /// Additional waypoints serving an active level, keyed by levels.txt Id.
    routes: Vec<TerrorRoute>,
    /// Snapshot from which the visible choices and their queued actions were made.
    shown: Option<WaypointView>,
    /// The action of this frame or of the keys since the last frame for the game state owner (travel or close).
    request: Option<super::Action>,
}

/// The retail close rules (module note); `D2R_WAYPOINT_CLOSE=0` turns them off.
pub fn close_rules_on() -> bool {
    std::env::var("D2R_WAYPOINT_CLOSE").map_or(true, |v| v != "0")
}

/// The states of a server open (module note): `states_from_menu` of its 0x63 fields and the confirmed level.
fn states_of(v: &WaypointView, d: &Destinations) -> Vec<WaypointState> {
    wp::states_from_menu(d, &WaypointMenuMessage { unit_id: v.object, history: v.history }, v.current_level)
}

/// Loads the tables before the overlay takes the reader (`read`), the layout after (`finish`).
pub struct WaypointTables {
    destinations: Option<Destinations>,
    names: Option<WaypointNames>,
    routes: Vec<TerrorRoute>,
}

#[derive(Debug, PartialEq, Eq)]
struct TerrorRoute {
    from: u16,
    to: u16,
    only_zone: Option<Vec<u16>>,
}

impl TerrorRoute {
    fn applies(&self, game: &crate::server_caps::TerrorGame) -> bool {
        game.contains(self.from) && self.only_zone.as_ref().is_none_or(|ids| {
            ids.iter().copied().map(u32::from).eq(game.active.iter().map(|&(id, _)| id))
        })
    }
}

/// Extract only explicit route hints. The calendar cannot activate a zone, extend a
/// deadline, or make the destination itself a terrorized area. When regular and
/// manual hints differ, require the full ordered group sent by the server.
fn terror_routes(bytes: &[u8]) -> Result<Vec<TerrorRoute>, String> {
    use std::collections::BTreeMap;
    use serde_json::Value;
    let data: Value = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).map_err(|e| e.to_string())?;
    let configs = data["desecrated_zones"].as_array().ok_or("missing desecrated_zones")?;
    let id = |v: &Value| u16::try_from(v.as_u64()?).ok().filter(|&n| n != 0);
    let mut hints = BTreeMap::<u16, BTreeMap<Vec<u16>, Option<u16>>>::new();
    for config in configs {
        let manual = config["manual_zones"].as_array().into_iter().flatten();
        for group in std::iter::once(config).chain(manual) {
            for zone in group["zones"].as_array().into_iter().flatten() {
                let Some(levels) = zone["levels"].as_array() else { continue };
                let ids: Vec<_> = levels.iter().filter_map(|area| id(&area["level_id"])).collect();
                for area in levels {
                    let Some(from) = id(&area["level_id"]) else { continue };
                    let to = id(&area["waypoint_level_id"]).filter(|&to| to != from);
                    let hint = hints.entry(from).or_default().entry(ids.clone()).or_insert(to);
                    if *hint != to {
                        *hint = None;
                    }
                }
            }
        }
    }
    let mut routes = Vec::new();
    for (from, zones) in hints {
        let Some(to) = zones.values().flatten().copied().next() else { continue };
        if zones.values().all(|&hint| hint == Some(to)) {
            routes.push(TerrorRoute { from, to, only_zone: None });
        } else {
            for (ids, hint) in zones {
                if let Some(to) = hint {
                    routes.push(TerrorRoute { from, to, only_zone: Some(ids) });
                }
            }
        }
    }
    Ok(routes)
}

impl WaypointTables {
    pub fn load(read: impl Fn(&str) -> Result<Vec<u8>, String> + Copy) -> Self {
        Self::load_for(read, crate::ruleset::d2r())
    }

    fn load_for(read: impl Fn(&str) -> Result<Vec<u8>, String> + Copy, native: bool) -> Self {
        let destinations = Destinations::load(read).map_err(|e| eprintln!("d2r-client presentation: waypoint destinations not read: {e}")).ok();
        let names = WaypointNames::load(read, wp::DEFAULT_LANGUAGE)
            .map_err(|e| eprintln!("d2r-client presentation: waypoint names not read: {e}"))
            .ok();
        let routes = if native {
            read("data/hd/global/excel/desecratedzones.json")
                .and_then(|bytes| terror_routes(&bytes))
                .unwrap_or_else(|e| {
                    eprintln!("d2r-client presentation: additional Terror Zone waypoints unavailable: {e}");
                    Vec::new()
                })
        } else {
            Vec::new()
        };
        Self { destinations, names, routes }
    }

    pub fn finish(self, assets: &Assets, variant: Variant) -> WaypointPresenter {
        let layout = WaypointsLayout::load(assets, variant).map_err(|e| eprintln!("d2r-client presentation: waypoints layout not read: {e}")).ok();
        WaypointPresenter { layout, destinations: self.destinations, names: self.names, routes: self.routes, ..WaypointPresenter::default() }
    }
}

impl WaypointPresenter {
    /// Refresh even for an unchanged menu, since a rotation can arrive while it is open.
    pub fn set_terror_game(&mut self, game: Option<&crate::server_caps::TerrorGame>) {
        self.terror.clear();
        let (Some(game), Some(destinations)) = (game, &self.destinations) else { return };
        let direct = destinations.iter().filter(|d| game.contains(d.level_id));
        let routes = self.routes.iter().filter(|route| route.applies(game)).filter_map(|route| destinations.by_level(route.to));
        for dest in direct.chain(routes) {
            let bit = usize::from(dest.waypoint);
            if self.terror.len() <= bit {
                self.terror.resize(bit + 1, false);
            }
            self.terror[bit] = true;
        }
    }

    /// Reload waypoint panel layout live when Large Font Mode toggles.
    pub fn reload_layout(&mut self, assets: &Assets, variant: Variant) {
        if let Ok(layout) = WaypointsLayout::load(assets, variant) {
            self.layout = Some(layout);
        }
    }

    pub fn is_open(&self) -> bool {
        self.panel.is_open()
    }

    /// Switch the open Waypoint Menu's active Act tab (`0..5`) for verification.
    pub fn set_tab(&mut self, tab: usize) {
        self.panel.set_tab(tab);
    }

    /// Active Act tab (`0..5`) of the Waypoint Menu.
    pub fn tab(&self) -> usize {
        self.panel.tab()
    }

    /// Frame start: follow the snapshot. True when the list opened this frame; the caller then closes the other left
    /// panels.
    pub fn follow(&mut self, view: Option<&WaypointView>) -> bool {
        self.follow_in_act(view, None)
    }

    /// [`Self::follow`] with the current act (`0..5`, from `WorldIdentity::act`) used as the
    /// initial tab when a fresh menu opens while room evidence is temporarily ambiguous.
    pub fn follow_in_act(&mut self, view: Option<&WaypointView>, fallback_act: Option<usize>) -> bool {
        let same_open = view.zip(self.dismissed).is_some_and(|(shown, dismissed)| {
            (shown.object, shown.opened) == (dismissed.object, dismissed.opened)
        });
        if !same_open {
            self.dismissed = None;
        }
        if view.is_none() {
            self.request = None;
        }
        let view = view.filter(|_| !same_open && self.layout.is_some() && self.names.is_some());
        let (Some(v), Some(d)) = (view, self.destinations.as_ref()) else {
            if self.shown.take().is_some() {
                self.cancel_pointer();
            }
            self.panel.set_open(false);
            return false;
        };
        let reopening = !self.panel.is_open()
            || self.shown.is_none_or(|old| (old.object, old.opened) != (v.object, v.opened));
        if reopening || self.shown != Some(*v) {
            self.states = states_of(v, d);
            self.shown = Some(*v);
            self.press.reset();
        }
        if reopening {
            let panel_view = WaypointsView { states: &self.states, terror: &self.terror };
            if panel_view.current().is_none()
                && let Some(act) = fallback_act
            {
                self.panel.set_tab(act);
            }
            self.panel.open_at(d, &panel_view);
        }
        reopening
    }

    /// Clear all per-game waypoint panel state on disconnect or character change so stale
    /// dismissed opens and queued requests never leak into a new game.
    pub fn reset(&mut self) {
        self.shown = None;
        self.dismissed = None;
        self.states.clear();
        self.terror.clear();
        self.request = None;
        self.active_pointer = None;
        self.modal_blocked = false;
        self.press.reset();
        self.panel.set_open(false);
        self.panel.set_tab(0);
    }

    /// Restore the same menu after a locally deferred close once no other panel would be displaced.
    pub fn restore_deferred_close(&mut self, view: Option<&WaypointView>) -> bool {
        let same_deferred = view.zip(self.dismissed).is_some_and(|(shown, dismissed)| {
            (shown.object, shown.opened) == (dismissed.object, dismissed.opened)
                && shown.close_deferrals != dismissed.close_deferrals
        });
        if !same_deferred {
            return false;
        }
        self.dismissed = None;
        self.follow(view)
    }

    /// Close the menu actually shown. A newer snapshot can arrive before the next draw.
    pub fn dismiss(&mut self) {
        if let Some(view) = self.shown.take() {
            self.request = Some(view.close_action());
            self.dismissed = Some(view);
            self.cancel_pointer();
        }
        self.panel.set_open(false);
    }

    pub fn bounds(&self, u: &Ui<'_>) -> Option<Rect> {
        self.layout.as_ref().filter(|_| self.panel.is_open()).map(|l| WaypointsPanel::bounds(u, l))
    }

    /// A change to the menu or pointer surface retires any press begun on the old draw.
    pub fn cancel_pointer(&mut self) {
        self.press.reset();
    }

    /// The list remains visible under a modal and gives the modal the pointer.
    pub fn block_input(&mut self, blocked: bool) {
        self.modal_blocked = blocked;
    }

    /// Draws the open list with the states of the current server open.
    pub fn draw(&mut self, u: &mut Ui<'_>) -> Option<WaypointsAction> {
        let blocked = self.press.blocks(u.input) || self.modal_blocked || u.pointer_blocked();
        if blocked && let Some(active) = self.active_pointer.take() && u.st.active == Some(active) {
            u.st.active = None;
        }
        let (Some(l), Some(d), Some(n)) = (self.layout.as_ref(), self.destinations.as_ref(), self.names.as_ref()) else { return None };
        if !self.panel.is_open() {
            return None;
        }
        self.panel.block_input(blocked);
        let before = u.st.active;
        let action = self.panel.draw(u, l, d, n, &WaypointsView { states: &self.states, terror: &self.terror });
        if !u.input.down || u.input.released {
            self.active_pointer = None;
        } else if u.input.pressed && u.st.active != before {
            self.active_pointer = u.st.active;
        }
        action
    }

    /// The travel or close waiting for the game state owner (one per frame drain).
    pub fn take_request(&mut self) -> Option<super::Action> {
        self.request.take()
    }

    /// The list's event after the frame (module note).
    pub fn on_event(&mut self, action: WaypointsAction) {
        match action {
            WaypointsAction::Choose { waypoint, level_id } => {
                let unlocked = self.states.get(usize::from(waypoint)) == Some(&WaypointState::Unlocked);
                self.request = self.shown.filter(|_| self.panel.is_open() && unlocked).map(|v| v.travel_action(level_id));
            }
            WaypointsAction::Close => self.dismiss(),
            WaypointsAction::SelectTab(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    //! Authored waypoint events. The installed case feeds the decoded menu and rooms through the original layouts.
    use super::*;
    use crate::presentation::Action;

    #[test]
    fn tz_retail_routes_use_only_unambiguous_installed_hints() {
        let data = br#"{"desecrated_zones":[{"zones":[{"levels":[
            {"level_id":2,"waypoint_level_id":1},{"level_id":3,"waypoint_level_id":3},
            {"level_id":4,"waypoint_level_id":5},{"level_id":42},{"level_id":65538,"waypoint_level_id":3}
        ]}],"manual_zones":[{"zones":[{"levels":[
            {"level_id":2,"waypoint_level_id":1},{"level_id":3},{"level_id":4,"waypoint_level_id":6},
            {"level_id":42,"waypoint_level_id":40},{"waypoint_level_id":109}
        ]}]}]}]}"#;
        assert_eq!(terror_routes(data).unwrap(), [TerrorRoute { from: 2, to: 1, only_zone: None }]);
        assert!(terror_routes(b"{}").is_err());
    }

    #[test]
    fn tz_retail_waypoints_use_destination_names_without_granting_travel() {
        use crate::server_caps::TerrorGame;
        use d2r_ui::assets::{Files, GameReader};

        let reader = GameReader::new().expect("installed files");
        let classic = WaypointTables::load_for(|path| {
            assert!(!path.ends_with("desecratedzones.json"));
            reader.read(path)
        }, false);
        assert!(classic.routes.is_empty());
        let tables = WaypointTables::load_for(|path| reader.read(path), true);
        let data = reader.read("data/hd/global/excel/desecratedzones.json").unwrap();
        let config: serde_json::Value = serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data)).unwrap();
        let manual = &config["desecrated_zones"][0]["manual_zones"][2]["zones"][0]["levels"];
        let active = manual.as_array().unwrap().iter().map(|l| (l["level_id"].as_u64().unwrap() as u32, 80)).collect();
        let assets = Assets::load(Box::new(reader)).unwrap();
        let mut panel = tables.finish(&assets, Variant::Expansion);
        let menu = WaypointView {
            object: 77, opened: 1, revision: 1, close_deferrals: 0, history: [0; 8], current_level: Some(1),
        };
        assert!(panel.follow(Some(&menu)));
        let states = panel.states.clone();
        let game = TerrorGame { active: vec![(2, 77), (17, 77), (108, 80), (111, 85), (121, 84), (123, 84)] };
        panel.set_terror_game(Some(&game));
        let names = panel.names.as_ref().unwrap();
        let marked: Vec<_> = panel.destinations.as_ref().unwrap().iter()
            .filter(|d| panel.terror.get(usize::from(d.waypoint)) == Some(&true))
            .map(|d| (d.waypoint, names.name(d).unwrap())).collect();
        assert_eq!(marked, [
            (0, "Rogue Encampment"), (1, "Cold Plains"), (29, "River of Flame"),
            (30, "Harrogath"), (31, "Frigid Highlands"), (35, "Halls of Pain"),
        ]);
        assert!(!game.contains(107));
        panel.on_event(WaypointsAction::Choose { waypoint: 29, level_id: 107 });
        assert_eq!(panel.take_request(), None);
        panel.set_terror_game(Some(&TerrorGame { active: vec![(8, 77)] }));
        assert!(panel.terror.is_empty(), "a sibling area cannot activate a route");
        // Spider Cavern has a Kurast Docks hint only in the manual group.
        panel.set_terror_game(Some(&TerrorGame { active: vec![(76, 80), (84, 80), (85, 80)] }));
        assert_eq!(panel.terror.iter().enumerate().filter_map(|(i, &v)| v.then_some(i)).collect::<Vec<_>>(), [19]);
        panel.set_terror_game(Some(&TerrorGame { active }));
        assert!(panel.terror[18], "the full manual group does mark Kurast Docks");
        assert_eq!(panel.states, states);
    }

    #[test]
    fn terror_rotation_maps_only_confirmed_destinations_and_never_grants_travel() {
        use crate::server_caps::TerrorGame;
        let (mut p, _) = shown();
        p.destinations = Some(Destinations::parse(
            "Id\tAct\tWaypoint\tLevelName\n2\t0\t255\tA\n3\t0\t1\tB\n4\t0\t2\tC\n40\t1\t9\tD\n",
        ).unwrap());
        let states = p.states.clone();
        p.set_terror_game(Some(&TerrorGame { active: vec![(2, 80), (40, 85), (4, 88)] }));
        assert_eq!(p.terror.iter().enumerate().filter_map(|(i, &v)| v.then_some(i)).collect::<Vec<_>>(), [2, 9]);
        p.on_event(WaypointsAction::Choose { waypoint: 2, level_id: 4 });
        assert_eq!(p.take_request(), None);
        p.set_terror_game(Some(&TerrorGame { active: vec![(3, 92)] }));
        assert_eq!(p.terror, [false, true]);
        p.set_terror_game(None);
        assert!(p.terror.is_empty());
        assert_eq!(p.states, states);
    }

    fn shown() -> (WaypointPresenter, WaypointView) {
        let mut p = WaypointPresenter::default();
        p.states = vec![WaypointState::Current, WaypointState::Unlocked, WaypointState::Locked];
        p.panel.set_open(true);
        let view = WaypointView { object: 77, opened: 1, revision: 4, ..WaypointView::default() };
        p.shown = Some(view);
        (p, view)
    }

    #[test]
    fn installed_waypoint_controls_use_configured_font_and_confirmed_menu_state() {
        use super::super::{GameMode, window::configured_overlay};
        use d2r_ui::assets::{Files, GameReader};
        use d2r_ui::draw::Tex;
        use d2r_ui::options::store::{self, MemBackend, Store};
        use d2r_ui::ui::Input;
        use std::sync::{Arc, RwLock};

        let reader = GameReader::new().expect("the installed game files");
        let mut reader = Some(reader);
        let menu = WaypointView {
            object: 77,
            opened: 1,
            revision: 4,
            close_deferrals: 0,
            history: [0x102, 3, 0, 0, 0, 0, 0, 0],
            current_level: Some(1),
        };
        for large in [false, true] {
            let reader = reader.take().map_or_else(GameReader::new, Ok).unwrap();
            let mut backend = MemBackend::default();
            backend.docs.insert(
                store::DOC.into(),
                serde_json::json!({"format": store::FORMAT, "version": store::CURRENT, "options": {"gameplay.large_font": large}}).to_string(),
            );
            let settings = Arc::new(RwLock::new(Store::load(Box::new(backend), |_| None)));
            let tables = WaypointTables::load(|path| reader.read(path));
            let mut overlay = configured_overlay(Box::new(reader), settings).unwrap();
            assert_eq!(overlay.assets.large_font(), large);
            assert_eq!(overlay.assets.text("@strClose"), "Close");

            for (mode, tabs) in [(GameMode::Classic, 4), (GameMode::Expansion, 5)] {
                let variant = mode.waypoints_variant();
                let mut presenter = WaypointPresenter {
                    layout: Some(WaypointsLayout::load(&overlay.assets, variant).unwrap()),
                    destinations: tables.destinations.clone(),
                    names: tables.names.clone(),
                    ..Default::default()
                };
                assert_eq!(presenter.names.as_ref().unwrap().layout_text("@Waypoint"), Some("Waypoint"));
                presenter.set_terror_game(Some(&crate::server_caps::TerrorGame { active: vec![(34, 86), (35, 91)] }));
                assert_eq!(presenter.terror.len(), 9);
                assert!(presenter.terror[8] && !presenter.terror[..8].contains(&true));
                presenter.set_terror_game(None);
                let layout = presenter.layout.as_ref().unwrap();
                assert_eq!(layout.title.as_ref().unwrap().text.as_deref(), Some("@Waypoint"));
                assert_eq!(layout.tabs.labels, ["I", "II", "III", "IV", "V"][..tabs]);
                assert_eq!(layout.close.as_ref().unwrap().tooltip.as_deref(), Some("@strClose"));
                let root = if large { [0., -856.] } else { [236., -651.] };
                let scale = if large { 1.16 } else { 1. };
                assert_eq!([layout.rect.x, layout.rect.y, layout.panel_scale], [root[0], root[1], scale]);
                let origin = [root[0] * 0.5, 1080. * 0.397 + root[1] * 0.5];
                let at = |x, y| [origin[0] + x * 0.5 * scale, origin[1] + y * 0.5 * scale];
                let row = |index: u8| at(300., 264. + f32::from(index) * 123. + 64.);
                let tab_rect = layout.tabs.rect(tabs - 1);
                let last_tab = at(tab_rect.x + tab_rect.w * 0.5, tab_rect.y + tab_rect.h * 0.5);
                let first_tab = at(190., 235.);
                let close = layout.close.as_ref().unwrap();
                let art = overlay.assets.sheet(&close.file).unwrap();
                let close_center = at(1075. + art.frame_w as f32 * 0.5, 9. + art.h as f32 * 0.5);
                let close_right = at(1075. + art.frame_w as f32 + 0.1, 9. + art.h as f32 * 0.5);

                let mut paint = |presenter: &mut WaypointPresenter, cursor, down, pressed, released| {
                    let mut event = None;
                    let input = Input { cursor, down, pressed, released, ..Default::default() };
                    let frame = overlay.custom(&input, 1920, 1080, |u| {
                        if let Some(rect) = presenter.bounds(u) {
                            assert!((rect.w - 1162. * 0.5 * scale).abs() < 0.01);
                            assert!((rect.h - 1507. * 0.5 * scale).abs() < 0.01);
                        }
                        event = presenter.draw(u);
                        assert_eq!(u.scale, 0.5, "the next client layer uses output scaling");
                    });
                    (event, frame)
                };
                let tip_alpha = |frame: &d2r_ui::overlay::FrameOut| {
                    frame.list.quads.iter().find_map(|q| matches!(q.tex, Tex::White).then_some(q.tint[3]))
                };
                assert!(paint(&mut presenter, close_center, false, false, false).1.list.quads.is_empty());
                assert!(presenter.follow(Some(&menu)));
                assert_eq!(&presenter.states[..3], &[WaypointState::Current, WaypointState::Unlocked, WaypointState::Locked]);
                let (_, initial) = paint(&mut presenter, close_center, false, false, false);
                assert_eq!(tip_alpha(&initial), None, "opening consumes inherited pointer state");
                let (_, frame) = paint(&mut presenter, close_center, false, false, false);
                assert_eq!(tip_alpha(&frame), Some(if large { 0.95 } else { 0.75 }));
                for point in [close_right, last_tab, row(0), row(1), row(2)] {
                    assert_eq!(tip_alpha(&paint(&mut presenter, point, false, false, false).1), None);
                }
                presenter.block_input(true);
                assert_eq!(tip_alpha(&paint(&mut presenter, close_center, false, false, false).1), None);
                presenter.block_input(false);

                // A modal may take the pointer after down and close before up.
                assert!(paint(&mut presenter, row(1), true, true, false).0.is_none());
                presenter.block_input(true);
                assert!(paint(&mut presenter, row(1), true, false, false).0.is_none());
                presenter.block_input(false);
                let (event, _) = paint(&mut presenter, row(1), false, false, true);
                assert_eq!(event, None, "the pre-modal press must not travel after the modal closes");
                assert!(presenter.is_open());
                assert_eq!(presenter.take_request(), None);

                // A window resize or focus loss uses the same pointer cancellation.
                assert!(paint(&mut presenter, row(1), true, true, false).0.is_none());
                presenter.cancel_pointer();
                assert_eq!(paint(&mut presenter, row(1), true, false, false).0, None);
                assert_eq!(paint(&mut presenter, row(1), false, false, true).0, None);
                assert_eq!(presenter.take_request(), None);

                assert!(paint(&mut presenter, row(1), true, true, false).0.is_none());
                let mut revised = menu;
                revised.revision += 1;
                revised.history[1] |= 1 << 3;
                assert!(!presenter.follow(Some(&revised)), "history changes within the displayed menu");
                assert_eq!(paint(&mut presenter, row(1), false, false, true).0, None);
                assert_eq!(presenter.take_request(), None);
                let menu = revised;

                let mut click = |p: &mut WaypointPresenter, cursor| {
                    assert!(paint(p, cursor, true, true, false).0.is_none());
                    paint(p, cursor, false, false, true)
                };
                for point in [row(0), row(2)] {
                    assert!(click(&mut presenter, point).0.is_none());
                    assert_eq!(presenter.take_request(), None);
                }
                for (point, tab) in [(last_tab, tabs - 1), (first_tab, 0)] {
                    let (event, _) = click(&mut presenter, point);
                    assert_eq!(event, Some(WaypointsAction::SelectTab(tab)));
                    presenter.on_event(event.unwrap());
                    assert_eq!(presenter.take_request(), None);
                }
                let (event, _) = click(&mut presenter, row(1));
                assert_eq!(event, Some(WaypointsAction::Choose { waypoint: 1, level_id: 3 }));
                presenter.on_event(event.unwrap());
                assert_eq!(presenter.take_request(), Some(menu.travel_action(3)));
                let (event, frame) = click(&mut presenter, close_center);
                assert_eq!(event, Some(WaypointsAction::Close));
                assert_eq!(frame.sounds, ["cursor_close_window_hd"]);
                presenter.on_event(event.unwrap());
                assert_eq!(presenter.take_request(), Some(Action::WaypointClose { object: 77, opened: 1 }));
                assert!(!presenter.follow(Some(&menu)) && !presenter.is_open());
                assert_eq!(presenter.take_request(), None);
                assert!(presenter.follow(Some(&WaypointView { opened: 2, ..menu })));
            }
        }
    }


    #[test]
    fn only_an_unlocked_choice_asks_for_travel() {
        let (mut p, _) = shown();
        for w in [0, 2, 9] {
            p.on_event(WaypointsAction::Choose { waypoint: w, level_id: 40 });
            assert_eq!(p.take_request(), None, "waypoint {w} is not Unlocked");
        }
        p.on_event(WaypointsAction::Choose { waypoint: 1, level_id: 3 });
        assert_eq!(p.take_request(), Some(Action::WaypointTravel { object: 77, opened: 1, revision: 4, level: 3 }));
        assert!(p.is_open(), "the list waits for the snapshot to drop the menu");
        p.on_event(WaypointsAction::SelectTab(1));
        assert_eq!(p.take_request(), None, "tabs are local");
    }

    #[test]
    fn a_local_close_asks_once_and_only_for_a_shown_list() {
        let (mut p, _) = shown();
        p.dismiss();
        assert_eq!(p.take_request(), Some(Action::WaypointClose { object: 77, opened: 1 }));
        p.dismiss();
        assert_eq!(p.take_request(), None, "already closed");
        let (mut p, _) = shown();
        // The close button: the panel closed itself before it returned Close.
        p.panel.set_open(false);
        p.on_event(WaypointsAction::Close);
        assert_eq!(p.take_request(), Some(Action::WaypointClose { object: 77, opened: 1 }));
        let (mut p, _) = shown();
        p.shown = None;
        p.dismiss();
        assert_eq!(p.take_request(), None, "no published menu: nothing to name");
    }

    #[test]
    fn reset_clears_dismissed_open_and_stale_request_for_rejoin() {
        let (mut p, view) = shown();
        p.dismiss();
        assert_eq!(p.dismissed, Some(view));
        assert!(p.request.is_some());
        p.reset();
        assert_eq!(p.dismissed, None);
        assert_eq!(p.shown, None);
        assert_eq!(p.take_request(), None);
        assert!(!p.is_open());
        assert_eq!(p.tab(), 0);
    }

    #[test]
    #[ignore = "requires the installed D2R archives"]
    fn installed_waypoint_press_cannot_cross_a_revision_or_reopen() {
        use d2r_ui::assets::{Files, GameReader};
        use d2r_ui::text::Fonts;
        use d2r_ui::ui::{Input, UiState};
        use d2_gs::waypoints::HISTORY_MARKER;

        let reader = GameReader::new().expect("installed D2R archives");
        let tables = WaypointTables::load(|path| reader.read(path));
        let assets = Assets::load(Box::new(reader)).unwrap();
        let mut fonts = Fonts::new(&assets).unwrap();
        let mut p = tables.finish(&assets, Variant::Expansion);
        let mut menu = WaypointView {
            object: 77, opened: 1, revision: 1, current_level: Some(1), close_deferrals: 0,
            history: [HISTORY_MARKER, 0b11, 0, 0, 0, 0, 0, 0],
        };
        let cursor = {
            let input = Input::default();
            let mut state = UiState::default();
            let ui = Ui::new(&assets, &mut fonts, &input, &mut state, 1920, 1080);
            let layout = p.layout.as_ref().unwrap();
            let origin = WaypointsPanel::origin(&ui, layout);
            let pos = layout.button_pos(1);
            [origin[0] + ui.px(pos[0]) + 4., origin[1] + ui.px(pos[1]) + 4.]
        };
        let mut state = UiState::default();
        let mut draw = |p: &mut WaypointPresenter, input: Input| {
            let mut ui = Ui::new(&assets, &mut fonts, &input, &mut state, 1920, 1080);
            p.draw(&mut ui)
        };
        let idle = || Input { cursor: [-1., -1.], ..Default::default() };
        let press = || Input { cursor, down: true, pressed: true, ..Default::default() };
        let release = || Input { cursor, released: true, ..Default::default() };
        assert!(p.follow(Some(&menu)));
        assert_eq!(draw(&mut p, idle()), None);
        for reopen in [false, true] {
            assert_eq!(draw(&mut p, press()), None);
            menu.revision += 1;
            if reopen {
                menu.opened += 1;
            } else {
                menu.history[1] |= 0b100;
            }
            assert_eq!(p.follow(Some(&menu)), reopen);
            assert_eq!(draw(&mut p, release()), None, "old press cannot use a new displayed revision");
            assert_eq!(p.take_request(), None);
        }
        assert_eq!(draw(&mut p, press()), None);
        let choice = draw(&mut p, release()).expect("fresh release chooses the unlocked destination");
        assert_eq!(choice, WaypointsAction::Choose { waypoint: 1, level_id: 3 });
        p.on_event(choice);
        assert_eq!(p.take_request(), Some(menu.travel_action(3)));

        let act_two = p.destinations.as_ref().unwrap().by_waypoint(9).unwrap().level_id;
        menu.opened += 1;
        menu.revision += 1;
        menu.current_level = Some(act_two);
        menu.history[1] |= 1 << 9;
        assert!(p.follow(Some(&menu)));
        assert_eq!(p.panel.tab(), 1, "a replacement open selects its confirmed current act");
        p.dismiss();
        assert_eq!(p.take_request(), Some(menu.close_action()));
        assert!(!p.follow(Some(&menu)), "a dismissed open stays closed");
    }

    #[test]
    fn installed_waypoint_panel_refreshes_the_current_row_from_confirmed_rooms() {
        use crate::waypoint_view::WaypointViews;
        use crate::world::ClientWorld;
        use d2r_ui::assets::{Files, GameReader};
        use d2r_ui::draw::Tex;
        use d2r_ui::text::Fonts;
        use d2r_ui::ui::{Input, UiState};
        use d2_gs::d2gs::decode_world;
        use d2_gs::waypoints::{HISTORY_MARKER, UNIT_OBJECT, WaypointMenu};
        use std::sync::Arc;

        let reader = GameReader::new().expect("the installed game files");
        let tables = [Variant::Original, Variant::Expansion].map(|variant| (variant, WaypointTables::load(|p| reader.read(p))));
        let assets = Assets::load(Box::new(reader)).unwrap();
        let mut presenters = tables.map(|(variant, tables)| tables.finish(&assets, variant));
        for p in &presenters {
            let destinations = p.destinations.as_ref().unwrap();
            assert_eq!(destinations.by_waypoint(1).map(|d| (d.level_id, d.act)), Some((3, 0)));
            assert!(p.layout.is_some() && p.names.is_some());
        }

        let mut world = ClientWorld::new("Sage");
        let mut views = WaypointViews::default();
        let apply = |world: &mut ClientWorld, bytes: &[u8]| {
            let (event, consumed) = decode_world(bytes).unwrap().unwrap();
            assert_eq!(consumed, bytes.len());
            world.apply(&event);
        };
        let publish = |views: &mut WaypointViews, world: &ClientWorld| {
            views.publish(&world.waypoints, world.current_level())
        };
        let menu = |object, bits| WaypointMenu { object, history: [HISTORY_MARKER, bits, 0, 0, 0, 0, 0, 0] }.encode();
        let mut fonts = Fonts::new(&assets).unwrap();
        let input = Input::default();
        let mut ui_state = UiState::default();
        let mut check_row = |p: &mut WaypointPresenter, expected| {
            assert_eq!(p.states[1], expected);
            let layout = p.layout.as_ref().unwrap();
            let look = layout.look(expected, false);
            let sheet = assets.sheet(look.file).unwrap();
            let mut ui = Ui::new(&assets, &mut fonts, &input, &mut ui_state, 1920, 1080);
            let origin = WaypointsPanel::origin(&ui, layout);
            let at = layout.button_pos(1);
            let pos = [origin[0] + ui.px(at[0]), origin[1] + ui.px(at[1])];
            assert_eq!(p.draw(&mut ui), None);
            let (draw, _, _) = ui.finish();
            assert!(draw.quads.iter().any(|q| {
                matches!(&q.tex, Tex::Sheet(s) if Arc::ptr_eq(s, &sheet)) && q.dst[..2] == pos
            }), "the installed row draws its {expected:?} sprite");
        };

        // Use decoded packets throughout. The 0x63 can be published without a known room.
        assert!(publish(&mut views, &world).is_none());
        apply(&mut world, &menu(77, 0b11));
        let first = publish(&mut views, &world).unwrap();
        assert_eq!((first.opened, first.current_level), (1, None));
        for p in &mut presenters {
            assert!(p.follow(Some(&first)));
            check_row(p, WaypointState::Unlocked);
            p.panel.set_tab(1);
        }

        apply(&mut world, &[0x07, 10, 0, 7, 0, 3]);
        let confirmed = publish(&mut views, &world).unwrap();
        assert_eq!((confirmed.opened, confirmed.history, confirmed.current_level), (first.opened, first.history, Some(3)));
        for p in &mut presenters {
            assert!(!p.follow(Some(&confirmed)), "a row update is not a server open");
            assert_eq!(p.panel.tab(), 1, "keep the selected tab");
            p.panel.set_tab(0);
            check_row(p, WaypointState::Current);
        }

        apply(&mut world, &[0x07, 11, 0, 7, 0, 4]);
        let ambiguous = publish(&mut views, &world).unwrap();
        assert_eq!((ambiguous.opened, ambiguous.current_level), (first.opened, None));
        for p in &mut presenters {
            assert!(!p.follow(Some(&ambiguous)));
            check_row(p, WaypointState::Unlocked);
            p.dismiss();
            assert_eq!(p.take_request(), Some(Action::WaypointClose { object: 77, opened: 1 }));
        }

        apply(&mut world, &[0x08, 11, 0, 7, 0, 4]);
        let restored = publish(&mut views, &world).unwrap();
        for p in &mut presenters {
            assert!(!p.follow(Some(&restored)) && !p.is_open(), "level changes cannot reopen a dismissed menu");
        }
        apply(&mut world, &menu(77, 0b01));
        let reopened = publish(&mut views, &world).unwrap();
        assert_eq!((reopened.opened, reopened.current_level), (2, Some(3)));
        for p in &mut presenters {
            assert!(p.follow(Some(&reopened)));
            check_row(p, WaypointState::Locked);
        }

        let availability = world.waypoints.availability().unwrap();
        apply(&mut world, &[0x05]);
        assert_eq!((world.current_level(), world.waypoints.opens()), (None, reopened.opened));
        assert_eq!(world.waypoints.availability(), Some(availability));
        assert!(publish(&mut views, &world).is_none());
        for p in &mut presenters {
            assert!(!p.follow(None) && !p.is_open(), "unload retires the prior menu");
        }

        for packet in [
            &[0x03, 1, 1, 0, 0, 0, 40, 0, 0, 0, 0, 0][..],
            &[0x07, 20, 0, 7, 0, 40],
            &[0x07, 21, 0, 7, 0, 41],
        ] {
            apply(&mut world, packet);
            assert_eq!(world.waypoints.availability(), Some(availability));
            assert!(publish(&mut views, &world).is_none(), "room evidence cannot reopen the previous menu");
        }
        assert_eq!(world.current_level(), None, "replacement rooms span levels");
        assert_eq!(availability.is_activated(9), Some(false), "rooms do not activate destinations");

        // A fresh server menu can appear while the replacement rooms are ambiguous.
        apply(&mut world, &menu(81, 0b10_0000_0001));
        let replacement = publish(&mut views, &world).unwrap();
        assert_eq!((replacement.opened, replacement.current_level), (reopened.opened + 1, None));
        for p in &mut presenters {
            assert!(p.follow(Some(&replacement)));
            assert_eq!(p.states[0], WaypointState::Unlocked);
            assert_eq!(p.states[9], WaypointState::Unlocked);
        }
        apply(&mut world, &[0x08, 21, 0, 7, 0, 41]);
        let arrived = publish(&mut views, &world).unwrap();
        assert_eq!((arrived.opened, arrived.history, arrived.current_level), (replacement.opened, replacement.history, Some(40)));
        for p in &mut presenters {
            assert!(!p.follow(Some(&arrived)));
            assert_eq!(p.states[0], WaypointState::Unlocked);
            assert_eq!(p.states[9], WaypointState::Current);
        }

        apply(&mut world, &[0x0A, UNIT_OBJECT, 81, 0, 0, 0]);
        assert!(publish(&mut views, &world).is_none());
        for p in &mut presenters {
            assert!(!p.follow(None) && !p.is_open());
        }
    }
}
