use super::*;

const HOLD: Duration = Duration::from_millis(2500);

fn strings() -> HashMap<String, String> {
    [
        ("EnteringTheRogueEncampment", "Entering The Rogue Encampment"),
        ("EnteringTheBloodMoor", "Entering The Blood Moor"),
        ("EnteringTheDenOfEvilInQuest", "Entering The Den of Evil"),
        ("EnteringTheCaveLevel1", "Entering The Cave Level 1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect()
}

/// AUTHORED rows in the installed shape (levels.txt `Id`, `LevelEntry`).
fn titles(den_hack: Option<&str>) -> EntryTitles {
    let rows = [
        (0, ""),
        (1, "EnteringTheRogueEncampment"),
        (2, "EnteringTheBloodMoor"),
        (8, "EnteringTheCaveLevel1"),
        (9, ""),
        (10, "EnteringSomewhereUnknown"),
    ];
    EntryTitles::new(rows.into_iter().map(|(id, k)| (id, k.to_owned())), &strings(), den_hack)
}

#[test]
fn titles_come_from_the_level_entry_keys() {
    let t = titles(Some("@EnteringTheDenOfEvilInQuest"));
    assert_eq!(t.title(1, None), Some("Entering The Rogue Encampment"));
    assert_eq!(t.title(2, Some(true)), Some("Entering The Blood Moor"));
    assert_eq!(t.title(9, None), None, "an empty LevelEntry has no title");
    assert_eq!(t.title(0, None), None);
    assert_eq!(t.title(77, None), None, "no row");
    assert_eq!(t.title(10, None), Some("EnteringSomewhereUnknown"), "a missing string shows its key, never invented text");
}

#[test]
fn the_den_uses_the_layout_key_while_its_quest_is_available() {
    let t = titles(Some("@EnteringTheDenOfEvilInQuest"));
    assert_eq!(t.title(8, Some(true)), Some("Entering The Den of Evil"));
    assert_eq!(t.title(8, Some(false)), Some("Entering The Cave Level 1"), "not available: the level's own LevelEntry");
    assert_eq!(t.title(8, None), Some("Entering The Cave Level 1"), "no 0x5E yet: the level's own LevelEntry");
    assert_eq!(t.title(2, Some(true)), Some("Entering The Blood Moor"), "only the Den swaps");
    let none = titles(None);
    assert_eq!(none.title(8, Some(true)), Some("Entering The Cave Level 1"), "no layout key: no swap");
}

#[test]
fn the_den_hack_is_read_from_the_layout_text() {
    // AUTHORED: the installed hudlevelnameshd.json shape, with a comment as the game's JSONC allows.
    let layout = r#"{
        "type": "LevelNamePanel", "name": "HUDLevelNames",
        // the panel
        "fields": { "anchor": { "x": 0.5, "y": 0.25 }, "displaySeconds": 2.5, "denOfEvilQuestHack": "@EnteringTheDenOfEvilInQuest" },
        "children": [ { "type": "TextBoxWidget", "name": "NameText", "fields": {} } ]
    }"#;
    assert_eq!(den_hack_of(layout).as_deref(), Some("@EnteringTheDenOfEvilInQuest"));
    assert_eq!(den_hack_of("{}"), None);
    assert_eq!(den_hack_of("not json"), None);
}

struct Run {
    banner: LevelBanner,
    t0: Instant,
}

impl Run {
    fn new() -> Self {
        Self { banner: LevelBanner::default(), t0: Instant::now() }
    }
    fn at(&mut self, ms: u64, game: Option<u32>, level: Option<u16>, covered: bool) -> Option<u16> {
        let i = Inputs { character: "Hero", game, level, covered, now: self.t0 + Duration::from_millis(ms) };
        self.banner.frame(i, HOLD)
    }
}

#[test]
fn the_join_shows_the_start_level_once_the_loading_screen_ends() {
    let mut r = Run::new();
    assert_eq!(r.at(0, None, Some(1), true), None, "not in a game yet");
    assert_eq!(r.at(100, Some(7), Some(1), true), None, "covered: held");
    assert_eq!(r.at(5000, Some(7), Some(1), true), None, "a long load does not use up the time");
    assert_eq!(r.at(5100, Some(7), Some(1), false), Some(1), "the world appears: the title starts");
    assert_eq!(r.at(7500, Some(7), Some(1), false), Some(1), "2.4 s after the start");
    assert_eq!(r.at(7600, Some(7), Some(1), false), None, "displaySeconds over");
    assert_eq!(r.at(9000, Some(7), Some(1), false), None, "no change, no title");
}

#[test]
fn a_border_crossing_shows_each_entry_and_restarts_the_time() {
    let mut r = Run::new();
    r.at(0, Some(7), Some(1), false);
    assert_eq!(r.at(3000, Some(7), Some(1), false), None);
    assert_eq!(r.at(3100, Some(7), Some(2), false), Some(2), "into the Blood Moor");
    assert_eq!(r.at(4000, Some(7), Some(1), false), Some(1), "back into the camp while the Moor's title shows: replaced");
    assert_eq!(r.at(6400, Some(7), Some(1), false), Some(1), "its own 2.5 s from 4000");
    assert_eq!(r.at(6500, Some(7), Some(1), false), None);
    assert_eq!(r.at(6600, Some(7), Some(2), false), Some(2), "out again");
}

#[test]
fn no_room_hides_the_title_and_keeps_the_level() {
    let mut r = Run::new();
    r.at(0, Some(7), Some(2), false);
    assert_eq!(r.at(500, Some(7), None, false), None, "no room: nothing drawn");
    assert_eq!(r.at(1000, Some(7), Some(2), false), Some(2), "the same level again: the running title, no restart");
    assert_eq!(r.at(2600, Some(7), Some(2), false), None, "still timed from 0");
    assert_eq!(r.at(3000, Some(7), None, false), None);
    assert_eq!(r.at(3500, Some(7), Some(2), false), None, "same level after a gap: no new title");
}

#[test]
fn a_travel_behind_the_loading_screen_shows_the_destination_when_it_ends() {
    let mut r = Run::new();
    r.at(0, Some(7), Some(1), false);
    r.at(3000, Some(7), Some(1), false);
    assert_eq!(r.at(4000, Some(7), Some(1), true), None, "waypoint pressed, loading");
    assert_eq!(r.at(4500, Some(7), Some(4), true), None, "arrived behind the loading panel");
    assert_eq!(r.at(6000, Some(7), Some(4), false), Some(4), "the panel ends: Entering The Stony Field");
    assert_eq!(r.at(8400, Some(7), Some(4), false), Some(4));
    assert_eq!(r.at(8500, Some(7), Some(4), false), None);
}

#[test]
fn a_new_game_shows_its_start_level_even_when_it_is_the_same() {
    let mut r = Run::new();
    r.at(0, Some(7), Some(1), false);
    assert_eq!(r.at(3000, Some(7), Some(1), false), None);
    assert_eq!(r.at(3100, None, None, true), None, "game left");
    assert_eq!(r.at(4000, Some(8), Some(1), false), Some(1), "next game, same camp: shown again");
    let mut other = LevelBanner::default();
    let i = |character, ms| Inputs { character, game: Some(9), level: Some(40), covered: false, now: r.t0 + Duration::from_millis(ms) };
    assert_eq!(other.frame(i("", 0), HOLD), None, "no character name yet");
    assert_eq!(other.frame(i("A", 100), HOLD), Some(40));
    assert_eq!(other.frame(i("B", 3000), HOLD), Some(40), "another character in the same seed is another game");
}

#[test]
fn a_check_frame_is_asked_once_per_title_after_it_started() {
    let mut r = Run::new();
    let mut d = Dumps::to("out");
    let mut step = |r: &mut Run, d: &mut Dumps, ms: u64, level: u16, covered: bool| {
        r.at(ms, Some(7), Some(level), covered);
        d.due(r.banner.showing(), r.t0 + Duration::from_millis(ms))
    };
    assert_eq!(step(&mut r, &mut d, 0, 1, true), None, "covered: not showing");
    assert_eq!(step(&mut r, &mut d, 100, 1, false), None, "started");
    assert_eq!(step(&mut r, &mut d, 600, 1, false), None, "500 ms in");
    assert_eq!(step(&mut r, &mut d, 700, 1, false), Some(PathBuf::from("out").join("banner-1-L1-ui.png")));
    assert_eq!(step(&mut r, &mut d, 800, 1, false), None, "once");
    assert_eq!(step(&mut r, &mut d, 3000, 2, false), None);
    assert_eq!(step(&mut r, &mut d, 3600, 2, false), Some(PathBuf::from("out").join("banner-2-L2-ui.png")));
    let mut off = Dumps::default();
    assert_eq!(off.due(Some((1, r.t0)), r.t0 + Duration::from_secs(1)), None, "no directory: no frames");
}

/// The resolved fields as the installed hudlevelnameshd.json and _profilehd.json give them (AUTHORED copy).
fn installed_like_fields() -> (Value, Value) {
    let panel = serde_json::json!({ "priority": -100, "anchor": { "x": 0.5, "y": 0.25 }, "displaySeconds": 2.5,
        "desecratedDisplaySeconds": 4.0, "denOfEvilQuestHack": "@EnteringTheDenOfEvilInQuest" });
    let name = serde_json::json!({ "style": { "pointSize": 54, "fontColor": { "r": 200, "g": 20, "b": 0 },
        "alignment": { "h": "center", "v": "bottom" },
        "dropShadow": { "shadowColor": { "r": 0, "g": 0, "b": 0, "a": 200 }, "offset": { "x": 3, "y": 3 } } } });
    (panel, name)
}

#[test]
fn the_look_reads_the_panel_and_its_name_text() {
    use d2r_ui::text::{HAlign, VAlign};
    let (panel, name) = installed_like_fields();
    let look = Look::of(&panel, &name).expect("look");
    assert_eq!(look.anchor, [0.5, 0.25]);
    assert_eq!(look.offset, [0., 0.]);
    assert_eq!(look.hold, Duration::from_millis(2500));
    assert_eq!(look.style.size, 54.);
    assert_eq!(look.style.color, [200. / 255., 20. / 255., 0., 1.]);
    assert_eq!(look.style.shadow, Some(([0., 0., 0., 200. / 255.], [3., 3.])));
    assert_eq!(look.style.kerning, 1.);
    assert!(matches!((look.style.h, look.style.v), (HAlign::Center, VAlign::Bottom)));
    assert!(Look::of(&serde_json::json!({ "anchor": { "x": 0.5 } }), &name).is_none(), "no displaySeconds: no title");
    assert!(Look::of(&panel, &serde_json::json!({})).is_none(), "no style: no title");
}

/// Check installed level titles and the layout style.
#[test]
fn installed_titles_and_look() {
    use d2r_ui::assets::{Assets, Face, GameReader};
    let reader = GameReader::new().expect("the installed game files");
    let tables = crate::presentation::tables::Tables::load(&reader);
    let t = tables.level_entries();
    assert_eq!(t.title(1, None), Some("Entering The Rogue Encampment"));
    assert_eq!(t.title(2, None), Some("Entering The Blood Moor"));
    assert_eq!(t.title(4, None), Some("Entering The Stony Field"));
    assert_eq!(t.title(8, Some(true)), Some("Entering The Den of Evil"));
    assert_eq!(t.title(40, None), Some("Entering Lut Gholein"));
    assert_eq!(t.title(109, None), Some("Entering Harrogath"));
    println!("level banner: Den of Evil without its quest: {:?}", t.title(8, Some(false)));
    let assets = Assets::load(Box::new(reader)).expect("assets");
    let look = Look::from_assets(&assets).expect("installed hudlevelnameshd.json");
    assert_eq!((look.anchor, look.offset, look.hold), ([0.5, 0.25], [0., 0.], Duration::from_millis(2500)));
    assert_eq!((look.style.size, look.style.color), (54., [200. / 255., 20. / 255., 0., 1.]));
    assert_eq!(look.style.shadow, Some(([0., 0., 0., 200. / 255.], [3., 3.])));
    assert_eq!(look.style.face, Face::Exocet);
}

/// Check the ink bounds of "Entering The Stony Field" at 1920 x 1080.
/// Expected red pixels span x 706..=1214 and y 237..=260.
#[test]
fn installed_title_ink_matches_the_retail_capture() {
    use d2r_ui::assets::{Assets, GameReader};
    use d2r_ui::text::Fonts;
    use d2r_ui::ui::{Input, UiState};
    let assets = Assets::load(Box::new(GameReader::new().expect("the installed game files"))).expect("assets");
    let mut look = Look::from_assets(&assets).expect("installed layout");
    look.style.shadow = None;
    let mut fonts = Fonts::new(&assets).expect("fonts");
    let mut state = UiState::default();
    let input = Input::default();
    let mut u = Ui::new(&assets, &mut fonts, &input, &mut state, 1920, 1080);
    let o = u.anchored(look.anchor, look.offset);
    let ink = u.text_bounds("Entering The Stony Field", &look.style, Rect::new(o[0], o[1], 0., 0.)).expect("ink");
    println!("level banner ink at 1920x1080: x {:.1}..{:.1} y {:.1}..{:.1} (retail 706..1215, 237..261)", ink.x, ink.right(), ink.y, ink.bottom());
    let near = |a: f32, b: f32, tol: f32| (a - b).abs() <= tol;
    assert!(near(ink.x, 706., 8.) && near(ink.right(), 1215., 8.), "horizontal {ink:?}");
    assert!(near(ink.y, 237., 5.) && near(ink.bottom(), 261., 5.), "vertical {ink:?}");
}

/// Retail capture (row terror-zone-entry-95032, 60 fps): "Entering The Blood Moor" and "Terrorized" appear in the
/// same frame (1.050 s) and leave in the same frame 4.0 s later (last at 5.050 s). The installed durations are 2.5 s and 4.0 s.
#[test]
fn terror_entry_keeps_the_area_name_up_with_the_terror_line() {
    let (name, terror) = (Duration::from_millis(2500), Some(Duration::from_secs(4)));
    let ms = Duration::from_millis;
    assert_eq!(lines_at(ms(0), name, terror), (true, true));
    assert_eq!(lines_at(ms(2500), name, terror), (true, true), "the name outlives displaySeconds");
    assert_eq!(lines_at(ms(3999), name, terror), (true, true));
    assert_eq!(lines_at(ms(4000), name, terror), (false, false), "both lines leave together");
    // Outside a terror zone the name keeps its own displaySeconds.
    assert_eq!(lines_at(ms(2499), name, None), (true, false));
    assert_eq!(lines_at(ms(2500), name, None), (false, false));
    // A clear removes the terror line at once; the name stays only inside its own time.
    assert_eq!(lines_at(ms(1000), name, None), (true, false));
    assert_eq!(lines_at(ms(3000), name, None), (false, false));
    // A shorter terror time never cuts the name short.
    assert_eq!(lines_at(ms(2000), name, Some(ms(1500))), (true, false));
}
