//! Summon (pet) portraits at the top left: one portrait per pet type the local player has, with the type's name,
//! a count for counted summons, and a life bar.
//! ON by default; `D2R_CLIENT_PET_PORTRAITS=0` turns it off ([`ENV`]).
//!
//! Retail parity is tentative.
//! - After the hireling, draw portraits in `pettype.txt` row order. The row index is the 0x7A pet type.
//!   Rows 12 to 15 are Dire Wolf (`fenris`), Spirit (`totem`), Vine and Bear (`grizzly`).
//! - Use the newest pet of the type for the icon and life bar (last arrival in `PetSession`).
//!   Updating an existing pet preserves its position.
//! - Select the first non-empty `miconN` whose `mclassN` matches the pet's monstats class (N = 1..4),
//!   falling back to `baseicon`. Load `data/hd/global/ui/hireables/<icon>.sprite` (120 x 120).
//! - `icontype` 2 shows the count, including one. Show life only for a single pet with `drawhp` (bit 5).
//!   Types 1 and 3 show life without a count. Skip other types. Life starts at 100% until a 0x7F update.
//!   Hide the bar at zero.
//! - Use the row's `name` string key (`strUI14` for Spirit). Using `overridenameN` for a matching
//!   `mclassN` on the D2R demon row remains a hypothesis.
//!
//! SOURCE (installed `hireablespanelhd.json` and `_profilehd.json`):
//! - `summonsUseSecondSet` true: the summons have their own set at `rect` + `secondSetPosition` (46, 266) + (0, -206)
//!   = (46, 60). Each next portrait is at `nextIconOffsetSecondSet` (`$SecondSetIconOffset`, x 175; the ref's
//!   portrait step is 175 px).
//! - `nameAlternationSecondSetY` 0: the names stay on one line (classic alternated them by 10 px).
//! - The `Template` children: `Name` and `Health`, as in the hireling frame (`d2r_ui::hireables_panel`, whose
//!   portrait, bar, name and opacity rules this module reuses); `Counter` (`TextBoxWidget`, `rect` 12, 70,
//!   `$MediumFontSize`, no face or colour: the style defaults).
//! - With `summonsUseSecondSet` false the summons follow the hireling in the first set (`nextIconOffset`).
//!
//! Retail captures of 2026-12-10 (4K, user Q28): the own hireling is the first portrait of the top row and the summons
//! follow it ("Amplisa", then "Golem"); without a hireling the first summon takes x 46 (refs 1 and 2). One Dire Wolf
//! draws the count "1" and a bar, two draw "2" and no bar. The bar colour follows life like the hireling's
//! (`HireablesLayout::bar_colors_for_life`). HYPOTHESIS: a dead hireling leaves no gap before the summons (no
//! capture of summons with a dead hireling).
//!
//! UNRESOLVED (not drawn): the summon portrait tooltip; other players' summons (retail never shows them).

use std::collections::HashMap;
use std::sync::OnceLock;

use d2r_ui::assets::Assets;
use d2r_ui::draw::Rect;
use d2r_ui::hireables_panel::{icon_sheet, HireablesLayout, BAR_BACK_SPRITE, BAR_SPRITE, LAYOUT};
use d2r_ui::jsonc::{self, Profile};
use d2r_ui::layout::WidgetNode;
use d2r_ui::style::style_of;
use d2r_ui::text::{Style, VAlign};
use d2r_ui::ui::Ui;
use d2_gs::hirelings::PetEntry;
use serde_json::Value;

/// Off switch (`0`, `off`, `false`, `no`): no portraits.
pub const ENV: &str = "D2R_CLIENT_PET_PORTRAITS";
/// Installed pet type table.
pub const PETTYPE_TXT: &str = "data/global/excel/pettype.txt";

/// One pettype.txt row (row index = pet type).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PetTypeRow {
    pub kind: String,
    pub icon_type: u8,
    pub draw_hp: bool,
    pub name: String,
    pub base_icon: String,
    /// (`mclassN`, `miconN`, `overridenameN`) for N = 1..4 with a class.
    pub classes: Vec<(u16, String, String)>,
}

impl PetTypeRow {
    /// First `miconN` for a matching `mclassN`, else `baseicon`. None means no icon.
    pub fn icon(&self, class: u16) -> Option<&str> {
        let by_class = self.classes.iter().find(|(c, icon, _)| *c == class && !icon.is_empty()).map(|(_, icon, _)| icon.as_str());
        by_class.or(Some(self.base_icon.as_str())).filter(|i| !i.is_empty())
    }

    /// The name key: the matching `overridenameN` (HYPOTHESIS), else `name`.
    pub fn name_key(&self, class: u16) -> &str {
        self.classes.iter().find(|(c, _, o)| *c == class && !o.is_empty()).map(|(_, _, o)| o.as_str()).unwrap_or(&self.name)
    }
}

/// The installed pet types in row order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PetTypes {
    pub rows: Vec<PetTypeRow>,
}

impl PetTypes {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().ok_or_else(|| format!("{PETTYPE_TXT}: empty"))?.split('\t').map(str::trim).collect();
        let col = |name: &str| header.iter().position(|h| h.eq_ignore_ascii_case(name));
        let (Some(kind), Some(icon_type)) = (col("pet type"), col("icontype")) else {
            return Err(format!("{PETTYPE_TXT}: no `pet type` / `icontype` column"));
        };
        let (draw_hp, name, base_icon) = (col("drawhp"), col("name"), col("baseicon"));
        let class_cols: Vec<_> = (1..=4).map(|n| (col(&format!("mclass{n}")), col(&format!("micon{n}")), col(&format!("overridename{n}")))).collect();
        let rows = lines
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let cells: Vec<&str> = l.split('\t').collect();
                let cell = |c: Option<usize>| c.and_then(|c| cells.get(c)).map(|v| v.trim()).unwrap_or("");
                // A boolean column read as the classic flag byte: any non-zero number sets the bit.
                let flag = |c: Option<usize>| cell(c).parse::<i64>().is_ok_and(|v| v != 0);
                PetTypeRow {
                    kind: cell(Some(kind)).to_string(),
                    icon_type: cell(Some(icon_type)).parse().unwrap_or(0),
                    draw_hp: flag(draw_hp),
                    name: cell(name).to_string(),
                    base_icon: cell(base_icon).to_string(),
                    classes: class_cols
                        .iter()
                        .filter_map(|&(c, i, o)| Some((cell(c).parse().ok()?, cell(i).to_string(), cell(o).to_string())))
                        .collect(),
                }
            })
            .collect();
        Ok(Self { rows })
    }

    /// The installed table, read once; None (logged once) when it cannot be read.
    pub fn installed() -> Option<&'static PetTypes> {
        static TYPES: OnceLock<Option<PetTypes>> = OnceLock::new();
        // Read only once the game files are open (`super::once_ready`): None before that, not for the whole process.
        super::once_ready(&TYPES, d2r_assets::gamefiles::active(), |files| {
            let read = files.read(PETTYPE_TXT).map_err(|e| e.to_string());
            read.and_then(|b| PetTypes::parse(&String::from_utf8_lossy(&b)))
                .map_err(|e| eprintln!("d2r-client: pet portraits: {PETTYPE_TXT} not read ({e}); no portraits"))
                .ok()
        })
        .and_then(Option::as_ref)
    }
}

/// One drawn portrait, in draw order (module note).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PetPortrait {
    pub pet_type: u8,
    /// The pettype icon name (`hireables/<icon>`).
    pub icon: String,
    /// The localization key of the name.
    pub name_key: String,
    /// `icontype` 2: the number of the player's pets of the type; None: no counter.
    pub count: Option<u32>,
    /// The bar's life percentage; None: no bar.
    pub life_percent: Option<u16>,
}

/// The local player's portraits from the server's pets (module note): pettype rows in order, one per row with a pet.
/// `life` gives a pet's last 0x7F percentage.
pub fn portraits(types: &PetTypes, pets: &[PetEntry], player: u32, life: impl Fn(u32) -> Option<u16>) -> Vec<PetPortrait> {
    let mut out = Vec::new();
    for (index, row) in types.rows.iter().enumerate() {
        if !matches!(row.icon_type, 1..=3) {
            continue;
        }
        let Ok(pet_type) = u8::try_from(index) else { break };
        let mine: Vec<&PetEntry> = pets.iter().filter(|p| p.owner == player && p.pet_type == pet_type).collect();
        // The roster's first pet is the newest one (module note).
        let Some(first) = mine.last() else { continue };
        let Some(icon) = row.icon(first.monster_class) else { continue };
        let count = u32::try_from(mine.len()).unwrap_or(u32::MAX);
        let percent = life(first.pet).unwrap_or(100).min(100);
        let bar = match row.icon_type {
            2 => count == 1 && row.draw_hp,
            _ => true,
        };
        out.push(PetPortrait {
            pet_type,
            icon: icon.to_string(),
            name_key: row.name_key(first.monster_class).to_string(),
            count: (row.icon_type == 2).then_some(count),
            life_percent: Some(percent).filter(|&p| bar && p > 0),
        });
    }
    out
}

/// Whether the off switch is unset (module note).
pub fn enabled() -> bool {
    super::switch_on(ENV)
}

/// The portraits the snapshot carries (play loop, clientui HOOK): empty when switched off, without a local
/// player or without the installed table.
pub fn inputs(pets: &d2_gs::hirelings::PetSession, player: Option<u32>) -> Vec<PetPortrait> {
    let (Some(player), Some(types)) = (player.filter(|_| enabled()), PetTypes::installed()) else { return Vec::new() };
    portraits(types, pets.entries(), player, |pet| pets.life_percent(pet))
}

/// Environment switch of the offline preview's AUTHORED summons (`--ui-preview`; not game data).
pub const OFFLINE_ENV: &str = "D2R_CLIENT_OFFLINE_PETS";

/// Server pet fixture with three
/// Dire Wolves (monstats 421 `fenris`), Heart of Wolverine (423), Carrion Vine (427 `vinecreature`, icon `vines`: the
/// ref's dark red vine; `plaguepoppy` 425 is green, `cycleoflife` 426 blue in the installed sprites) and a Grizzly
/// (428), in a shuffled cast order (the portraits follow the pettype rows).
pub fn ref_pets(player: u32) -> Vec<PetEntry> {
    [(15u8, 428u16), (12, 421), (14, 427), (12, 421), (13, 423), (12, 421)]
        .into_iter()
        .enumerate()
        .map(|(i, (pet_type, monster_class))| PetEntry { pet: 900 + i as u32, owner: player, pet_type, monster_class, name: None })
        .collect()
}

/// The offline preview's portraits: the ref set with `D2R_CLIENT_OFFLINE_PETS=1`, else none.
pub fn offline_sample() -> Vec<PetPortrait> {
    let on = std::env::var(OFFLINE_ENV).is_ok_and(|v| !v.is_empty() && v != "0");
    match PetTypes::installed().filter(|_| on && enabled()) {
        Some(types) => portraits(types, &ref_pets(1), 1, |_| None),
        None => Vec::new(),
    }
}

/// The installed string tables of the pet names, in lookup order. ui's `Assets` reads `ui.json` (most names);
/// `monsters.json` holds `UIFenirsui` "Dire Wolf" and the demon override names, which `Assets` does not read.
pub const NAME_TABLES: [&str; 2] = ["data/local/lng/strings/ui.json", "data/local/lng/strings/monsters.json"];
/// The text column of [`NAME_TABLES`]: the one `d2r_ui::assets` reads (English UI for now; a future locale
/// setting changes both).
pub const NAME_LANGUAGE: &str = "enUS";

/// The pettype name keys of the installed tables with their text ([`NAME_TABLES`], first table wins), read once the
/// game files are open (`super::once_ready`); None before.
fn installed_names() -> Option<&'static HashMap<String, String>> {
    static NAMES: OnceLock<HashMap<String, String>> = OnceLock::new();
    super::once_ready(&NAMES, d2r_assets::gamefiles::active().zip(PetTypes::installed()), |(files, types)| {
        let wanted: Vec<&str> = types.rows.iter().flat_map(|r| std::iter::once(r.name.as_str()).chain(r.classes.iter().map(|c| c.2.as_str()))).filter(|k| !k.is_empty()).collect();
        let mut out = HashMap::new();
        for table in NAME_TABLES {
            let Ok(bytes) = files.read(table) else {
                eprintln!("d2r-client: pet portraits: {table} not read");
                continue;
            };
            let Ok(Value::Array(rows)) = serde_json::from_slice::<Value>(strip_bom(&bytes)) else { continue };
            for r in &rows {
                let (Some(k), Some(v)) = (r.get("Key").and_then(Value::as_str), r.get(NAME_LANGUAGE).and_then(Value::as_str)) else { continue };
                if wanted.iter().any(|w| w.eq_ignore_ascii_case(k)) {
                    out.entry(k.to_ascii_lowercase()).or_insert_with(|| v.to_string());
                }
            }
        }
        out
    })
}

fn strip_bom(b: &[u8]) -> &[u8] {
    b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)
}

/// The text of a pettype name key: the UI strings, then [`NAME_TABLES`]. Key case is ignored (pettype.txt writes
/// `strUI14` and `StrUI4`; the tables keep their own case).
pub fn name_of(strings: &HashMap<String, String>, key: &str) -> Option<String> {
    strings
        .get(key)
        .cloned()
        .or_else(|| installed_names().and_then(|n| n.get(&key.to_ascii_lowercase())).cloned())
        .or_else(|| strings.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.clone()))
}

/// The summons' set of the installed layout (module note), in layout units.
#[derive(Clone, Debug)]
pub struct PetLayout {
    /// The hireling frame's layout: portrait, bar, name and opacity rules.
    pub frame: HireablesLayout,
    /// The first summon's entry origin.
    pub origin: [f32; 2],
    /// The step to the next summon.
    pub step: [f32; 2],
    /// The `Counter` box origin relative to the entry and its style; None: no counter in the layout.
    pub counter: Option<([f32; 2], Style)>,
}

impl PetLayout {
    pub fn load(assets: &Assets) -> Result<Self, String> {
        Self::from_tree(&assets.layout(LAYOUT), &assets.profile, HireablesLayout::load(assets)?)
    }

    pub fn from_tree(tree: &Value, profile: &Profile, frame: HireablesLayout) -> Result<Self, String> {
        let root = WidgetNode::from_value(tree).map_err(|e| format!("{LAYOUT}: {e}"))?;
        let f = root.resolved_fields(profile).unwrap_or(Value::Null);
        let second = f.get("summonsUseSecondSet").and_then(Value::as_bool).unwrap_or(false);
        let (origin, step) = if second {
            let at = jsonc::xy_of(f.get("secondSetPosition"));
            ([frame.origin[0] + at[0], frame.origin[1] + at[1]], jsonc::xy_of(f.get("nextIconOffsetSecondSet")))
        } else {
            // The hireling's set (module note); the caller starts after the hireling.
            (frame.origin, frame.next_offset)
        };
        let counter = root.at_path(&["Template", "Counter"]).ok().flatten().filter(|n| n.kind() == "TextBoxWidget").map(|n| {
            let nf = n.resolved_fields(profile).unwrap_or(Value::Null);
            let r = jsonc::rect_of(nf.get("rect"));
            let mut style = style_of(nf.get("style").unwrap_or(&Value::Null));
            // The box has no size: its rect origin is the text's top-left.
            style.v = VAlign::Top;
            ([r.x, r.y], style)
        });
        Ok(Self { frame, origin, step, counter })
    }

    /// Entry origin of summon `index` in layout units.
    pub fn entry(&self, index: usize) -> [f32; 2] {
        let n = index as f32;
        [self.origin[0] + n * self.step[0], self.origin[1] + n * self.step[1]]
    }
}

/// The window's portrait state: the layout, read on the first frame.
#[derive(Default)]
pub struct Pets {
    layout: OnceLock<Option<PetLayout>>,
}

impl Pets {
    fn layout(&self, assets: &Assets) -> Option<&PetLayout> {
        self.layout
            .get_or_init(|| PetLayout::load(assets).map_err(|e| eprintln!("d2r-client: pet portraits: layout not read ({e})")).ok())
            .as_ref()
    }

    /// Draws the snapshot's portraits (presentation window, clientui HOOK, beside the hireling frame) from set
    /// entry `first` (1 after a drawn hireling) and returns the rectangles it drew, which the world pointer treats as UI.
    pub fn draw(&self, u: &mut Ui<'_>, portraits: &[PetPortrait], first: usize) -> Vec<Rect> {
        if portraits.is_empty() {
            return Vec::new();
        }
        let Some(l) = self.layout(u.assets) else { return Vec::new() };
        draw_portraits(u, l, portraits, first)
    }
}

/// Draws `portraits` with layout `l` (module rules) from set entry `first` and returns the drawn rectangles.
pub fn draw_portraits(u: &mut Ui<'_>, l: &PetLayout, portraits: &[PetPortrait], first: usize) -> Vec<Rect> {
    let mut drawn = Vec::new();
    let portrait_a = l.frame.opacities()[0];
    let scale = u.scale;
    // Missing art leaves no gap (classic: a missing icon draws nothing and does not advance).
    let mut index = first;
    for p in portraits {
        let Some(sheet) = u.sheet(&icon_sheet(&p.icon)) else {
            continue;
        };
        let o = u.anchored([0., 0.], l.entry(index));
        index += 1;
        let size = [sheet.frame_w as f32 * scale, sheet.h as f32 * scale];
        let portrait = Rect::new(o[0], o[1], size[0], size[1]);
        u.image_in(&sheet, 0, portrait, [1., 1., 1., portrait_a]);
        drawn.push(portrait);
        drawn.extend(p.life_percent.and_then(|percent| draw_bar(u, &l.frame, o, percent)));
        if let (Some(count), Some((at, style))) = (p.count, l.counter.as_ref()) {
            let r = Rect::new(o[0] + at[0] * scale, o[1] + at[1] * scale, 0., 0.);
            drawn.extend(u.text_bounds(&count.to_string(), style, r));
        }
        let name = name_of(&u.assets.strings, &p.name_key);
        if let (Some(n), Some(text)) = (l.frame.name.as_ref(), name.filter(|t| !t.is_empty())) {
            let at = [o[0] + n.anchor[0] * size[0], o[1] + n.anchor[1] * size[1]];
            drawn.extend(u.text_bounds(&text, &n.style, Rect::new(at[0], at[1], 0., 0.)));
        }
    }
    drawn
}

/// Draws the party frame bar of an entry at `o` (output pixels) for a life `percent` (the hireling frame's rule and
/// colours, `HireablesLayout::bar_colors_for_life`) and returns the bar rect; None when nothing was drawn.
pub fn draw_bar(u: &mut Ui<'_>, frame: &HireablesLayout, o: [f32; 2], percent: u16) -> Option<Rect> {
    let [_, fill_a, back_a] = frame.opacities();
    let scale = u.scale;
    let fraction = (f32::from(percent) / 100.).clamp(0., 1.);
    let r = frame.bar.rect;
    let bar = Rect::new(o[0] + r.x * scale, o[1] + r.y * scale, r.w * scale, r.h * scale);
    let fill = Rect { w: bar.w * fraction, ..bar };
    if let Some(c) = frame.bar_colors_for_life(Some(percent)) {
        u.fill(bar, c.background);
        if fill.w > 0. {
            u.fill(fill, c.fill);
        }
        Some(bar)
    } else if let (Some(back), Some(front)) = (u.sheet(BAR_BACK_SPRITE), u.sheet(BAR_SPRITE)) {
        u.image_in(&back, 0, bar, [1., 1., 1., back_a]);
        if fill.w > 0. {
            u.image_part(&front, 0, [0., 0., front.frame_w as f32 * fraction, front.h as f32], fill, [1., 1., 1., fill_a]);
        }
        Some(bar)
    } else {
        None
    }
}

#[test]
fn pet_session_portrait_tracks_confirmed_life_and_removal() {
    use d2_gs::hirelings::{PetPacket, PetSession};

    // These two public method names belong to d2-gs and must survive client renames.
    let entries: fn(&PetSession) -> &[PetEntry] = PetSession::entries;
    let life: fn(&PetSession, u32) -> Option<u16> = PetSession::life_percent;
    let types = PetTypes {
        rows: vec![PetTypeRow::default(), PetTypeRow {
            icon_type: 1,
            base_icon: "pet".into(),
            ..Default::default()
        }],
    };
    let show = |s: &PetSession| portraits(&types, entries(s), 7, |id| life(s, id));
    let mut session = PetSession::new();
    let update = |added| PetPacket::Update { added, pet_type: 1, monster_class: 8, owner: 7, pet: 42 };
    session.apply(&update(true));
    session.apply(&PetPacket::UnitLife { is_player: false, percent: 63, unit: 42, level: 1 });
    let shown = show(&session);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].life_percent, Some(63));
    session.apply(&update(false));
    assert!(show(&session).is_empty());
}
