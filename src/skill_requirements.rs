//! The installed skills.txt rows as [`SkillRequirements`] for the skill-point guard
//! (`d2_gs::skill_packets::LocalSkills::request_skill_point`). A row this loader cannot read exactly is
//! [`Unavailable`]: the client then sends no skill-point request for that skill.
//!
//! Table assumptions remain unverified for D2R.
//! - Skill ids follow file order. [`SkillRequirementsTable::parse`] checks the comment column `*Id`
//!   against each row index.
//! - Resolve `charclass` to a playerclass.txt byte and `reqskill1..3` by `skill` name to 16-bit ids.
//!   `maxlvl`, `reqlevel`, `reqstr`, `reqdex`, `reqint` and `reqvit` are 16-bit values. `InGame` is a flag.
//! - Skip the `Expansion` divider (empty `Code`) when matching class ids to the player. The resulting
//!   ids are ama 0, sor 1, nec 2, pal 3, bar 4, dru 5 and ass 6. The installed D2R table adds war 7.
//!   Class 7 is available only in a native session with negotiated Warlock support.
//! - Blank `skpoints` costs one point. Formulas can depend on the level including item and shrine bonuses.
//!   The last bonus report (0x21) may be stale. Only blank and non-negative integer constants give
//!   exact costs here. Other expressions yield [`Unavailable::PointFormula`].
//!
//! Installed skills.txt (3.3.93847) has 429 rows with `*Id` equal to the row index. All 240 class rows
//! (30 per class, ama..ass and war) have `skpoints` blank, `InGame` 1, `maxlvl` 20 and blank `reqstr` / `reqdex` /
//! `reqint` / `reqvit`; `reqskill` names resolve to `skill` rows.
//!
//! The point-spend guard requires a known cost. This loader marks a formula row unavailable.

use std::collections::{BTreeMap, HashMap};

use d2_gs::skill_packets::SkillRequirements;
use d2r_ui::playtest_hud::Side;

pub const SKILLS: &str = "data/global/excel/skills.txt";
pub const PLAYERCLASS: &str = "data/global/excel/playerclass.txt";

/// Why a skill's requirements are not known exactly. The client sends no skill-point request for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// The table could not be read (the whole table is unavailable).
    Table(String),
    /// No such skills.txt row.
    NotInTable,
    /// `charclass` blank: no player class can spend points on it.
    NoClass,
    /// `charclass` is not a playerclass.txt `Code`.
    UnknownClass(String),
    /// A `reqskill` name that is no skills.txt `skill`.
    UnknownRequiredSkill(String),
    /// `skpoints` is an expression the client cannot evaluate exactly (it uses the level with bonuses).
    PointFormula(String),
    /// A numeric column holds a value that is not a plain integer of the compiled width.
    BadNumber { column: &'static str, value: String },
}

/// skills.txt requirements by skill id.
#[derive(Clone, Debug, Default)]
pub struct SkillRequirementsTable {
    rows: Vec<Result<SkillRequirements, Unavailable>>,
    hands: HashMap<u16, SkillRule>,
}

/// The installed hand flags are independent of rank, item ownership and point requirements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillRule {
    pub charclass: String,
    pub left: bool,
    pub right: bool,
    pub passive: bool,
}

/// Session policy shared by the picker and its action consumer. Never cache capabilities in
/// installed tables, which can load before a connection is negotiated.
#[derive(Clone, Copy, Debug)]
pub struct SkillSession {
    native: bool,
    warlock: bool,
}

impl SkillSession {
    pub fn current() -> Self {
        Self::new(crate::ruleset::d2r(), crate::ruleset::negotiated_caps())
    }

    pub fn new(native: bool, caps: u32) -> Self {
        use d2_gs::d2r::{ALL_CAPABILITIES, CAP_WARLOCK, REQUIRED_CAPABILITIES};
        let needed = REQUIRED_CAPABILITIES | CAP_WARLOCK;
        Self { native, warlock: native && caps & needed == needed && caps & !ALL_CAPABILITIES == 0 }
    }

    pub fn allows_class(self, class: Option<u8>) -> bool {
        class != Some(7) || self.warlock
    }

    pub(crate) fn offers(self, rule: &SkillRule, side: Side) -> bool {
        (rule.charclass != "war" || self.warlock)
            && !rule.passive
            && match side {
                Side::Left => rule.left,
                Side::Right => !self.native || rule.right,
            }
    }

    /// Recheck native selections, including saved hotkeys that did not come from a painted tile.
    /// Keep the classic command path unchanged for its existing skills.
    pub fn allows_hand(self, rules: Option<&SkillRequirementsTable>, skill: u16, side: Side) -> bool {
        let rule = rules.and_then(|table| table.hands.get(&skill));
        if self.native {
            rule.is_some_and(|r| self.offers(r, side))
        } else {
            !rule.is_some_and(|r| r.charclass == "war")
        }
    }
}

pub(crate) fn skill_rules_of(skills_txt: &str) -> HashMap<u16, SkillRule> {
    let (header, rows) = rows(skills_txt);
    hand_rules(&header, &rows)
}

fn hand_rules(header: &[&str], rows: &[Vec<&str>]) -> HashMap<u16, SkillRule> {
    let col = |key| header.iter().position(|name| name.eq_ignore_ascii_case(key));
    let (Some(id), Some(class), Some(left), Some(passive)) = (col("*Id"), col("charclass"), col("leftskill"), col("passive")) else {
        return HashMap::new();
    };
    let right = col("rightskill");
    rows.iter().filter_map(|row| {
        let id = cell(row, id).parse::<u16>().ok()?;
        Some((id, SkillRule {
            charclass: cell(row, class).to_owned(),
            left: cell(row, left) == "1",
            right: right.is_some_and(|i| cell(row, i) == "1"),
            passive: cell(row, passive) == "1",
        }))
    }).collect()
}

/// The skills.txt / playerclass.txt columns this loader reads.
const COLUMNS: [&str; 14] = [
    "skill", "*Id", "charclass", "InGame", "reqlevel", "reqstr", "reqdex", "reqint", "reqvit", "reqskill1", "reqskill2", "reqskill3", "maxlvl", "skpoints",
];

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).into_owned()
}

fn rows(text: &str) -> (Vec<&str>, Vec<Vec<&str>>) {
    let mut lines = text.lines();
    let header = lines.next().unwrap_or("").split('\t').map(str::trim).collect();
    let rows = lines.filter(|l| !l.trim().is_empty()).map(|l| l.split('\t').map(str::trim).collect()).collect();
    (header, rows)
}

fn cell<'a>(row: &[&'a str], col: usize) -> &'a str {
    row.get(col).copied().unwrap_or("")
}

/// A WORD column: blank = 0.
fn word(column: &'static str, v: &str) -> Result<u16, Unavailable> {
    if v.is_empty() {
        return Ok(0);
    }
    v.parse().map_err(|_| Unavailable::BadNumber { column, value: v.to_string() })
}

/// Blank `skpoints` costs one point. A plain non-negative integer gives the exact cost.
pub fn point_cost(skpoints: &str) -> Result<u32, Unavailable> {
    if skpoints.is_empty() {
        return Ok(1);
    }
    skpoints.parse::<u32>().map_err(|_| Unavailable::PointFormula(skpoints.to_string()))
}

/// playerclass.txt `Code` -> class id (rows in order, the divider with an empty `Code` left out).
pub fn class_ids(playerclass_txt: &str) -> Result<HashMap<String, u8>, String> {
    let (header, rows) = rows(playerclass_txt);
    let code = header.iter().position(|h| h.eq_ignore_ascii_case("Code")).ok_or("playerclass.txt has no `Code` column")?;
    let codes: Vec<&str> = rows.iter().map(|r| cell(r, code)).filter(|c| !c.is_empty()).collect();
    codes.iter().enumerate().map(|(i, c)| Ok((c.to_string(), u8::try_from(i).map_err(|_| "playerclass.txt has more than 256 classes".to_string())?))).collect()
}

impl SkillRequirementsTable {
    /// `read` is any installed-file reader (`data/...` path -> bytes): `CatalogFiles::read` on the active
    /// `d2r_assets::gamefiles::GameFiles`, or `d2r_ui::assets::Files::read` on the window's reader.
    pub fn load(read: impl Fn(&str) -> Result<Vec<u8>, String>) -> Result<Self, String> {
        let skills = read(SKILLS).map_err(|e| format!("{SKILLS}: {e}"))?;
        let classes = read(PLAYERCLASS).map_err(|e| format!("{PLAYERCLASS}: {e}"))?;
        Self::parse(&text(&skills), &text(&classes))
    }

    /// Fails only when a column is missing or a `*Id` differs from its row index (record order not the id order).
    pub fn parse(skills_txt: &str, playerclass_txt: &str) -> Result<Self, String> {
        let classes = class_ids(playerclass_txt)?;
        let (header, rows) = rows(skills_txt);
        let col = |name: &str| header.iter().position(|h| *h == name).ok_or(format!("skills.txt has no `{name}` column"));
        for name in COLUMNS {
            col(name)?;
        }
        let c = |name: &str| col(name).unwrap_or(usize::MAX);
        let (name, id, class, in_game, max) = (c("skill"), c("*Id"), c("charclass"), c("InGame"), c("maxlvl"));
        let (level, str_, dex, int, vit, points) = (c("reqlevel"), c("reqstr"), c("reqdex"), c("reqint"), c("reqvit"), c("skpoints"));
        let reqs = [c("reqskill1"), c("reqskill2"), c("reqskill3")];
        let mut ids: BTreeMap<&str, u16> = BTreeMap::new();
        for (i, r) in rows.iter().enumerate() {
            let star = cell(r, id);
            if !star.is_empty() && star.parse::<usize>().ok() != Some(i) {
                return Err(format!("skills.txt row {i} has `*Id` {star}"));
            }
            let i = u16::try_from(i).map_err(|_| "skills.txt has more than 65535 rows")?;
            // the linker keeps the first row of a name
            ids.entry(cell(r, name)).or_insert(i);
        }
        let row = |r: &Vec<&str>| -> Result<SkillRequirements, Unavailable> {
            let code = cell(r, class);
            if code.is_empty() {
                return Err(Unavailable::NoClass);
            }
            let class = *classes.get(code).ok_or_else(|| Unavailable::UnknownClass(code.to_string()))?;
            let mut req_skills = [None; 3];
            for (slot, &col) in req_skills.iter_mut().zip(&reqs) {
                let n = cell(r, col);
                if !n.is_empty() {
                    *slot = Some(*ids.get(n).ok_or_else(|| Unavailable::UnknownRequiredSkill(n.to_string()))?);
                }
            }
            Ok(SkillRequirements {
                class: Some(class),
                in_game: word("InGame", cell(r, in_game))? != 0,
                req_level: word("reqlevel", cell(r, level))?,
                req_str: word("reqstr", cell(r, str_))?,
                req_dex: word("reqdex", cell(r, dex))?,
                req_int: word("reqint", cell(r, int))?,
                req_vit: word("reqvit", cell(r, vit))?,
                req_skills,
                max_level: i32::from(word("maxlvl", cell(r, max))?),
                points: Some(point_cost(cell(r, points))?),
            })
        };
        Ok(Self { rows: rows.iter().map(row).collect(), hands: hand_rules(&header, &rows) })
    }

    /// The requirements of `skill`, or why a skill-point request must not be sent for it.
    pub fn get(&self, skill: u16) -> Result<&SkillRequirements, Unavailable> {
        match self.rows.get(usize::from(skill)) {
            Some(Ok(r)) => Ok(r),
            Some(Err(e)) => Err(e.clone()),
            None => Err(Unavailable::NotInTable),
        }
    }

    /// Rows read (skill ids `0..len`).
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLASSES: &str = "Player Class\tCode\nAmazon\tama\nSorceress\tsor\nNecromancer\tnec\nPaladin\tpal\nBarbarian\tbar\nExpansion\t\nDruid\tdru\nAssassin\tass\nWarlock\twar\n";
    const HEAD: &str = "skill\t*Id\tcharclass\tInGame\treqlevel\treqstr\treqdex\treqint\treqvit\treqskill1\treqskill2\treqskill3\tmaxlvl\tskpoints\n";

    fn table(rows: &str) -> SkillRequirementsTable {
        SkillRequirementsTable::parse(&format!("{HEAD}{rows}"), CLASSES).unwrap()
    }

    #[test]
    fn native_warlock_needs_the_negotiated_class_and_installed_hand_flags() {
        use d2_gs::d2r::{ALL_CAPABILITIES, CAP_WARLOCK, REQUIRED_CAPABILITIES};
        let native = SkillSession::new(true, REQUIRED_CAPABILITIES | CAP_WARLOCK);
        let mut table = SkillRequirementsTable::default();
        table.hands = skill_rules_of(
            "*Id\tcharclass\tleftskill\trightskill\tpassive\n\
             300\twar\t\t1\t\n301\twar\t1\t0\t\n302\twar\t1\t1\t1\n303\tsor\t1\t0\t\n",
        );
        for session in [
            SkillSession::new(false, ALL_CAPABILITIES),
            SkillSession::new(true, 0),
            SkillSession::new(true, REQUIRED_CAPABILITIES),
            SkillSession::new(true, CAP_WARLOCK),
            SkillSession::new(true, u32::MAX),
        ] {
            assert!(session.allows_class(Some(6)));
            assert!(!session.allows_class(Some(7)));
            assert!(!session.allows_hand(Some(&table), 300, Side::Right));
        }
        assert!(native.allows_class(Some(7)));
        let hands = |id| [Side::Left, Side::Right].map(|side| native.allows_hand(Some(&table), id, side));
        assert_eq!(hands(300), [false, true]);
        assert_eq!(hands(301), [true, false]);
        assert_eq!(hands(302), [false, false]);
        assert_eq!(hands(44), [false, false], "the low byte of 300 is a different skill");
        assert!(!native.allows_hand(None, 300, Side::Right));
        assert!(SkillSession::new(false, 0).offers(&table.hands[&303], Side::Right));
    }

    #[test]
    fn class_ids_skip_the_divider() {
        let ids = class_ids(CLASSES).unwrap();
        let get = |c: &str| ids.get(c).copied();
        assert_eq!(["ama", "sor", "nec", "pal", "bar", "dru", "ass", "war"].map(get), [0, 1, 2, 3, 4, 5, 6, 7].map(Some));
        assert!(class_ids("Player Class\n").is_err());
    }

    #[test]
    fn installed_style_rows_give_exact_requirements() {
        let t = table(
            "Attack\t0\t\t1\t\t\t\t\t\t\t\t\t\t\n\
             Prayer\t1\tpal\t1\t1\t\t\t\t\t\t\t\t20\t\n\
             Cleansing\t2\tpal\t1\t12\t\t\t\t\tPrayer\t\t\t20\t\n\
             Redemption\t3\tpal\t1\t30\t\t\t\t\tPrayer\tCleansing\t\t20\t\n",
        );
        assert_eq!(t.len(), 4);
        assert_eq!(t.get(0), Err(Unavailable::NoClass));
        let r = *t.get(3).unwrap();
        assert_eq!((r.class, r.in_game, r.req_level, r.req_skills, r.max_level, r.points), (Some(3), true, 30, [Some(1), Some(2), None], 20, Some(1)));
        assert_eq!((r.req_str, r.req_dex, r.req_int, r.req_vit), (0, 0, 0, 0));
        assert_eq!(t.get(4), Err(Unavailable::NotInTable));
    }

    #[test]
    fn unknown_values_make_the_skill_unavailable() {
        let t = table(
            "A\t0\txyz\t1\t1\t\t\t\t\t\t\t\t20\t\n\
             B\t1\tsor\t1\t1\t\t\t\t\tNope\t\t\t20\t\n\
             C\t2\tsor\t1\t1\t\t\t\t\t\t\t\t20\tlvl+1\n\
             D\t3\tsor\t1\tsix\t\t\t\t\t\t\t\t20\t\n\
             E\t4\tsor\t1\t1\t25\t\t\t\t\t\t\t0\t2\n",
        );
        assert_eq!(t.get(0), Err(Unavailable::UnknownClass("xyz".into())));
        assert_eq!(t.get(1), Err(Unavailable::UnknownRequiredSkill("Nope".into())));
        assert_eq!(t.get(2), Err(Unavailable::PointFormula("lvl+1".into())));
        assert_eq!(t.get(3), Err(Unavailable::BadNumber { column: "reqlevel", value: "six".into() }));
        let e = *t.get(4).unwrap();
        assert_eq!((e.class, e.req_str, e.max_level, e.points), (Some(1), 25, 0, Some(2)), "maxlvl 0 stays 0 (the guard reads it as 20)");
    }

    #[test]
    fn point_costs_and_table_errors() {
        assert_eq!([point_cost(""), point_cost("1"), point_cost("3")], [Ok(1), Ok(1), Ok(3)]);
        assert!(matches!(point_cost("-1"), Err(Unavailable::PointFormula(_))));
        assert!(SkillRequirementsTable::parse("skill\t*Id\n", CLASSES).is_err(), "missing columns");
        assert!(SkillRequirementsTable::parse(&format!("{HEAD}A\t5\tsor\t1\t1\t\t\t\t\t\t\t\t20\t\n"), CLASSES).is_err(), "*Id differs from the row");
    }

    #[test]
    fn load_reads_both_installed_tables() {
        let skills = format!("\u{feff}{HEAD}Prayer\t0\tpal\t1\t1\t\t\t\t\t\t\t\t20\t\n");
        let read = |rel: &str| match rel {
            SKILLS => Ok(skills.as_bytes().to_vec()),
            PLAYERCLASS => Ok(CLASSES.as_bytes().to_vec()),
            _ => Err(format!("no {rel}")),
        };
        let t = SkillRequirementsTable::load(read).unwrap();
        assert_eq!(t.get(0).map(|r| r.class), Ok(Some(3)), "the BOM is stripped before the header");
        assert!(SkillRequirementsTable::load(|rel: &str| Err(format!("no {rel}"))).is_err());
    }
}
