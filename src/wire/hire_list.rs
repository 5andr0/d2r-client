//! The mercenary hire list of the hire NPCs (Kashya, Greiz, Asheara, Qual-Kehk): the list request
//! (C2S 0x38 action 3), the offer values the original shows per 0x4E offer, and the hire activation (C2S 0x36 or the
//! replace confirmation first).
//!
//! When 0x27 starts an interaction with class 0xFC, 0xC6, 0x203 or 0x96, request offers with
//! 0x38 (action 3, NPC GUID, local player GUID or -1). Expect 0x4F and up to ten 0x4E offers.
//! The opening trigger is tentative. Reopening the dialog after a talk does not request the list again.
//!
//! Offer labels use 0xD28 (level), 0xD26 (life), 0xD27 (defense), 0xD29 (cost) and `HireDesc`.
//! Header 0xD24 includes carried and banked gold. 0xD25 indicates no offers.
//! Ask for confirmation (0xD18, Yes 0xD10 / No 0xD11) before replacing pet type 7 or a dead
//! Expansion hireling (0x9B name id other than -1). A separate roster count is unavailable.
//! Send 0x36 with the NPC GUID and name id, then show 0xD19 for up to 60 seconds or until the
//! interaction ends. Packet 0x2A cannot identify the submitted offer.
//!
//! Match the name id to the version's `NameFirst`..`NameLast` range to determine the act.
//!
//! Table: the installed D2R `hireling.txt` (and `mercenaries.json` for the name key ids). D2R added rows 30..38
//! (more Act 2 types in Nightmare and Hell, the Act 5 one-hand barbarian); the 1.14d archive table has Id 0..29
//! only, so a 1.14d game rolls among rows with Id <= 29. Native offers use the full installed roster
//! for the joined game version, preserving table order and the first level bracket.
//!
//! Offer estimates use the act's first level bracket. For a hired unit, use the highest matching
//! version and id bracket at or below its level, applying `level - row.Level` increments.
//! For example, row 1 at level 95 uses the level 67 bracket with 28 increments. D2R's `Def/Lvl`
//! is 23 instead of 22 in 1.14d, giving defense 1388 instead of 1360. Show only level and cost
//! for the offer and take actual stats from 0x9E / 0x9F.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Monstats classes that offer hirelings.
pub const HIRE_NPC_CLASSES: [u16; 4] = [0xFC, 0xC6, 0x203, 0x96];
/// 0x38 action 3: the hire list request.
pub const LIST_REQUEST: u32 = 3;
/// hireling.txt `Version` of the Expansion rows (0 Classic).
pub const VERSION_EXPANSION: u32 = 100;
/// The last hireling.txt `Id` of the 1.14d archive table (module note).
pub const CLASSIC_LAST_ID: u32 = 29;
/// Maximum wait for a hire result.
pub const HIRE_WAIT_MS: u64 = 60_000;

/// String ids of the hire list texts (module note).
pub mod text {
    pub const GOLD_HEADER: u16 = 0xD24;
    pub const NO_HIRES: u16 = 0xD25;
    pub const LIFE: u16 = 0xD26;
    pub const DEFENSE: u16 = 0xD27;
    pub const LEVEL: u16 = 0xD28;
    pub const COST: u16 = 0xD29;
    pub const REPLACE: u16 = 0xD18;
    pub const YES: u16 = 0xD10;
    pub const NO: u16 = 0xD11;
    pub const WAITING: u16 = 0xD19;
}

/// The installed hireling table.
pub const HIRELING_TXT: &str = "data/global/excel/hireling.txt";
/// The installed hireling name strings (`Key` -> numeric `id`).
pub const MERCENARIES_JSON: &str = "data/local/lng/strings/mercenaries.json";
/// The installed skill table (`skill` -> `*Id`), for the offer's skill icons.
pub const SKILLS_TXT: &str = "data/global/excel/skills.txt";

/// One hireling.txt row (the columns the roll reads).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HireRow {
    pub id: u32,
    pub version: u32,
    pub class: u32,
    /// 1-based, as in the table.
    pub act: u32,
    pub difficulty: u32,
    pub level: i32,
    pub gold: i32,
    pub exp_per_level: i32,
    pub hp: i32,
    pub hp_per_level: i32,
    pub defense: i32,
    pub def_per_level: i32,
    pub strength: i32,
    pub str_per_level: i32,
    pub dexterity: i32,
    pub dex_per_level: i32,
    pub damage_min: i32,
    pub damage_max: i32,
    pub dmg_per_level: i32,
    /// The string key of the type text (D2R: `strhirespecial2`, `skillname99`; empty for Act 5).
    pub hire_desc: String,
    /// `NameFirst` / `NameLast` as string ids (None: a key the installed strings do not have).
    pub names: Option<(u16, u16)>,
    /// `Skill1..3` as skills.txt ids (names that do not resolve are left out). The panel's three `Skill#` icons
    /// show them (HYPOTHESIS: the first three skill columns of the rolled row).
    pub skills: Vec<u16>,
}

/// The values the original shows for one offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RolledMerc {
    /// The hireling.txt row rolled.
    pub row: u32,
    pub class: u32,
    pub level: i32,
    pub hp: i32,
    pub strength: i32,
    pub dexterity: i32,
    pub defense: i32,
    pub cost: i32,
    pub experience: i64,
    pub damage_min: i32,
    pub damage_max: i32,
    pub hire_desc: String,
    pub skills: Vec<u16>,
}

/// The game a roll is made for (the join flags and the local player's confirmed level).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HireGame {
    /// 0 Normal, 1 Nightmare, 2 Hell.
    pub difficulty: u8,
    pub expansion: bool,
}

#[derive(Debug, Default)]
pub struct HireTables {
    pub rows: Vec<HireRow>,
}

fn columns(header: &str) -> HashMap<&str, usize> {
    header.split('\t').enumerate().map(|(i, h)| (h.trim(), i)).collect()
}

/// skills.txt `skill` -> `*Id`.
pub fn skill_ids(skills: &str) -> HashMap<String, u16> {
    let mut lines = skills.trim_start_matches('\u{feff}').lines();
    let col = columns(lines.next().unwrap_or(""));
    let (Some(&name), Some(&id)) = (col.get("skill"), col.get("*Id")) else { return HashMap::new() };
    lines
        .filter_map(|l| {
            let cells: Vec<&str> = l.split('\t').map(str::trim).collect();
            let n = *cells.get(name)?;
            (!n.is_empty()).then_some(())?;
            Some((n.to_owned(), cells.get(id)?.parse().ok()?))
        })
        .collect()
}

/// `Key` -> numeric `id` of an installed string file.
pub fn key_ids(json: &str) -> Result<HashMap<String, u16>, String> {
    let value: serde_json::Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    let rows = value.as_array().ok_or("not a string array")?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            let id = u16::try_from(r.get("id")?.as_u64()?).ok()?;
            Some((r.get("Key")?.as_str()?.to_owned(), id))
        })
        .collect())
}

impl HireTables {
    /// `hireling.txt` with the name key ids of `mercenaries.json` (`key_ids`) and the skills.txt ids (`skill_ids`).
    pub fn parse(hireling: &str, keys: &HashMap<String, u16>, skill_ids: &HashMap<String, u16>) -> Result<Self, String> {
        let mut lines = hireling.trim_start_matches('\u{feff}').lines();
        let col = columns(lines.next().ok_or("empty hireling.txt")?);
        let need = |name: &str| col.get(name).copied().ok_or(format!("{HIRELING_TXT}: no `{name}` column"));
        let ids = [
            "Id", "Version", "Class", "Act", "Difficulty", "Level", "Gold", "Exp/Lvl", "HP", "HP/Lvl", "Defense",
            "Def/Lvl", "Str", "Str/Lvl", "Dex", "Dex/Lvl", "Dmg-Min", "Dmg-Max", "Dmg/Lvl",
        ]
        .map(|c| need(c));
        let ix: Vec<usize> = ids.into_iter().collect::<Result<_, _>>()?;
        let (desc, first, last) = (need("HireDesc")?, need("NameFirst")?, need("NameLast")?);
        let skill_cols: Vec<usize> = (1..=3).filter_map(|i| col.get(format!("Skill{i}").as_str()).copied()).collect();
        let mut rows = Vec::new();
        for line in lines {
            let cells: Vec<&str> = line.split('\t').map(str::trim).collect();
            let cell = |i: usize| cells.get(i).copied().unwrap_or("");
            // Rows without a `Version` are the table's comment and `Expansion` marker rows.
            if cell(ix[1]).is_empty() {
                continue;
            }
            let n = |k: usize| -> Result<i32, String> {
                let v = cell(ix[k]);
                if v.is_empty() {
                    return Ok(0);
                }
                v.parse().map_err(|_| format!("{HIRELING_TXT}: `{v}` is not a number"))
            };
            let u = |k: usize| n(k).map(|v| v.max(0) as u32);
            let names = keys.get(cell(first)).copied().zip(keys.get(cell(last)).copied());
            rows.push(HireRow {
                id: u(0)?,
                version: u(1)?,
                class: u(2)?,
                act: u(3)?,
                difficulty: u(4)?,
                level: n(5)?,
                gold: n(6)?,
                exp_per_level: n(7)?,
                hp: n(8)?,
                hp_per_level: n(9)?,
                defense: n(10)?,
                def_per_level: n(11)?,
                strength: n(12)?,
                str_per_level: n(13)?,
                dexterity: n(14)?,
                dex_per_level: n(15)?,
                damage_min: n(16)?,
                damage_max: n(17)?,
                dmg_per_level: n(18)?,
                hire_desc: cell(desc).to_owned(),
                names,
                skills: skill_cols.iter().filter_map(|&c| skill_ids.get(cell(c)).copied()).collect(),
            });
        }
        Ok(Self { rows })
    }

    /// The installed tables, read once; None (logged once) when they cannot be read.
    pub fn installed() -> Option<&'static HireTables> {
        static TABLES: OnceLock<Option<HireTables>> = OnceLock::new();
        let files = d2r_assets::gamefiles::active()?;
        TABLES
            .get_or_init(|| {
                let text = |rel: &str| {
                    files.read(rel).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("{rel}: {e}"))
                };
                let skills = text(SKILLS_TXT).map(|t| skill_ids(&t)).unwrap_or_else(|e| {
                    eprintln!("clientwire: {e}; the hire offers show no skill icons");
                    HashMap::new()
                });
                let read = text(MERCENARIES_JSON)
                    .and_then(|j| key_ids(&j))
                    .and_then(|keys| text(HIRELING_TXT).and_then(|h| HireTables::parse(&h, &keys, &skills)));
                read.map_err(|e| eprintln!("clientwire: hire tables not read ({e}); offers show their names only")).ok()
            })
            .as_ref()
    }

    fn version(expansion: bool) -> u32 {
        if expansion {
            VERSION_EXPANSION
        } else {
            0
        }
    }

    fn roster(&self, expansion: bool, d2r: bool) -> impl Iterator<Item = &HireRow> {
        let version = Self::version(expansion);
        self.rows.iter().filter(move |r| r.version == version && (d2r || r.id <= CLASSIC_LAST_ID))
    }

    /// Zero-based act containing `name_id`, defaulting to zero.
    pub fn merc_act(&self, expansion: bool, name_id: u16) -> u32 {
        self.merc_act_for(expansion, name_id, crate::ruleset::d2r())
    }

    fn merc_act_for(&self, expansion: bool, name_id: u16, d2r: bool) -> u32 {
        self.roster(expansion, d2r)
            .find(|r| r.names.is_some_and(|(a, b)| (a..=b).contains(&name_id)))
            .map_or(0, |r| r.act.saturating_sub(1))
    }

    /// Calculate an offer using its seed, zero-based act and player level.
    pub fn roll(&self, game: HireGame, seed: u32, act: u32, player_level: i32) -> Option<RolledMerc> {
        self.roll_for(game, seed, act, player_level, crate::ruleset::d2r())
    }

    fn roll_for(&self, game: HireGame, seed: u32, act: u32, player_level: i32, d2r: bool) -> Option<RolledMerc> {
        const MUL: u64 = 0x6AC6_90C5;
        let mut base = None;
        let candidates: Vec<&HireRow> = self
            .roster(game.expansion, d2r)
            .filter(|r| r.act == act + 1 && r.difficulty == u32::from(game.difficulty) + 1)
            .filter(|r| *base.get_or_insert(r.level) == r.level)
            .collect();
        let n = candidates.len() as u32;
        if n == 0 {
            return None;
        }
        // The seed's state: low = seed, high = 666; one step for the row, a peek for the level.
        let (mut low, mut high) = (seed, 666u32);
        let step = u64::from(low) * MUL + u64::from(high);
        (low, high) = (step as u32, (step >> 32) as u32);
        let pick = if n.is_power_of_two() { low & (n - 1) } else { low % n };
        let row = candidates[pick as usize];
        let peek = (u64::from(low) * MUL + u64::from(high)) as u32 % 5;
        let level = (peek as i32 + player_level - 5).max(2);
        let diff = level - row.level;
        let hp = (row.hp + row.hp_per_level * diff).max(40);
        let strength = (row.strength + ((row.str_per_level * diff) >> 3)).max(10);
        let dexterity = (row.dexterity + ((row.dex_per_level * diff) >> 3)).max(10);
        let cost = (row.gold * (15 * diff + 100) / 100).max(row.gold);
        let experience = (i64::from(level + 1) * i64::from(row.exp_per_level) * i64::from(level) * i64::from(level)).max(0);
        let defense = (row.defense + row.def_per_level * diff).max(0);
        let damage = (row.dmg_per_level * diff) >> 3;
        Some(RolledMerc {
            row: row.id,
            class: row.class,
            level,
            hp,
            strength,
            dexterity,
            defense,
            cost,
            experience,
            damage_min: (row.damage_min + damage).max(0),
            damage_max: (row.damage_max + damage).max(1),
            hire_desc: row.hire_desc.clone(),
            skills: row.skills.clone(),
        })
    }

    /// The values of one 0x4E offer in `game` for a player of `player_level`.
    pub fn offer(&self, game: HireGame, name_id: u16, seed: u32, player_level: i32) -> Option<RolledMerc> {
        self.roll(game, seed, self.merc_act(game.expansion, name_id), player_level)
    }
}

/// Result of activating an offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    /// 0x36 at once.
    Hire,
    /// The replace confirmation (0xD18, Yes / No) first.
    Confirm,
}

/// The activation of an offer (module note): `has_hireling` a confirmed local hireling, `dead_hireling` the last
/// 0x9B named one, `expansion` the game's flag.
pub fn activation(has_hireling: bool, dead_hireling: bool, expansion: bool) -> Activation {
    if has_hireling || (expansion && dead_hireling) {
        Activation::Confirm
    } else {
        Activation::Hire
    }
}

/// The hire dialog: the open list, the replace confirmation and the wait for the result.
///
/// The Hire row hides the NPC menu until the list is dismissed. Sending a hire, ending the
/// interaction (0x62), removing the NPC or loading an act also closes the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HireState {
    /// The request batch shown by the normal window (diagnostic input can omit it).
    pub request: Option<u64>,
    /// The NPC whose hire list is open.
    pub open: Option<u32>,
    /// The offer waiting for the replace confirmation.
    pub confirming: Option<u16>,
    /// The offer sent with 0x36 and the deadline of the wait (ms of the session clock).
    pub waiting: Option<(u16, u64)>,
}

impl HireState {
    /// The interaction ended (0x62, the NPC's removal, an act load): the list, the confirmation and the wait go.
    pub fn close(&mut self) -> bool {
        let changed = *self != Self::default();
        *self = Self::default();
        changed
    }

    pub fn expire(&mut self, now_ms: u64) -> bool {
        if self.waiting.is_some_and(|(_, at)| now_ms >= at) {
            self.waiting = None;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two rows of each Act 1 bracket, one later bracket of the same act, and Act 5 for the name range.
    fn tables() -> HireTables {
        let row = |id, act, difficulty, level, desc: &str, names| HireRow {
            id,
            version: 100,
            class: 271,
            act,
            difficulty,
            level,
            gold: 1000,
            exp_per_level: 100,
            hp: 60,
            hp_per_level: 9,
            defense: 15,
            def_per_level: 8,
            strength: 35,
            str_per_level: 10,
            dexterity: 45,
            dex_per_level: 15,
            damage_min: 1,
            damage_max: 3,
            dmg_per_level: 8,
            hire_desc: desc.into(),
            names,
            skills: vec![8, 11],
        };
        HireTables {
            rows: vec![
                row(0, 1, 1, 3, "strhirespecial1", Some((3411, 3451))),
                row(1, 1, 1, 3, "strhirespecial2", Some((3411, 3451))),
                row(30, 1, 1, 9, "d2r-only", Some((3411, 3451))),
                row(2, 1, 1, 25, "later bracket", Some((3411, 3451))),
                row(24, 5, 1, 28, "", Some((10835, 10901))),
            ],
        }
    }

    #[test]
    fn native_hire_roster_keeps_version_names_and_level_brackets() {
        let mut t = tables();
        let game = HireGame { difficulty: 0, expansion: true };
        for seed in 0..16 {
            assert!(t.roll_for(game, seed, 0, 50, true).unwrap().row <= 1, "later level bracket");
        }
        let row = t.rows.iter_mut().find(|r| r.id == 30).unwrap();
        row.act = 2;
        row.names = Some((5000, 5010));
        assert_eq!(t.merc_act_for(true, 5005, false), 0);
        assert_eq!(t.merc_act_for(true, 5005, true), 1);
        assert_eq!(t.merc_act_for(false, 5005, true), 0);
        assert_eq!(t.roll_for(game, 0, 1, 50, true).unwrap().row, 30);
        assert_eq!(t.roll_for(game, 0, 1, 50, false), None);
        assert_eq!(t.roll_for(HireGame { expansion: false, ..game }, 0, 1, 50, true), None);
    }

    #[test]
    fn native_hire_roll_installed_act_two_and_five() {
        use std::collections::BTreeSet;

        d2r_assets::gamefiles::require();
        let t = HireTables::installed().expect("installed hire tables");
        for (act, difficulty, extra) in [(1, 1, 30..=32), (1, 2, 33..=35), (4, 0, 36..=36), (4, 1, 37..=37), (4, 2, 38..=38)] {
            let game = HireGame { difficulty, expansion: true };
            let picks = |d2r| (0..64).map(|seed| t.roll_for(game, seed, act, 90, d2r).unwrap().row).collect::<BTreeSet<_>>();
            let mut expected = picks(false);
            assert!(expected.iter().all(|&id| id <= CLASSIC_LAST_ID));
            assert_eq!(expected.len(), if act == 1 { 3 } else { 2 });
            expected.extend(extra);
            assert_eq!(picks(true), expected);
        }
        let nightmare = HireGame { difficulty: 1, expansion: true };
        assert_eq!(t.roll_for(nightmare, 0, 1, 90, true).unwrap().row, 30, "installed row order");
        assert_eq!(t.roll_for(nightmare, 0, 1, 90, false).unwrap().row, 9);
    }

    #[test]
    fn wire_hire_roll() {
        let t = tables();
        let normal = HireGame { difficulty: 0, expansion: true };
        // Kashya in Normal at player level 99, name 0x0D57 and seed 0x66DF8539. The roll
        // picks the second row (0x66DF8539 * 0x6AC690C5 + 666: low 0x89079777 & 1 = 1; the peek gives 1 % 5)
        // and level 1 + 99 - 5 = 95, the level of the live hireling (0x9E stat 12 = 0x5F).
        assert_eq!(t.merc_act(true, 0x0D57), 0);
        assert_eq!(t.merc_act(true, 10835), 4);
        assert_eq!(t.merc_act(true, 7), 0, "no range: act 0");
        let m = t.offer(normal, 0x0D57, 0x66DF_8539, 99).unwrap();
        assert_eq!((m.row, m.level, m.hire_desc.as_str()), (1, 95, "strhirespecial2"));
        let diff = 95 - 3;
        assert_eq!(m.hp, 60 + 9 * diff);
        assert_eq!(m.strength, 35 + ((10 * diff) >> 3));
        assert_eq!(m.cost, 1000 * (15 * diff + 100) / 100);
        assert_eq!(m.experience, 96 * 100 * 95 * 95);
        // A low player: level 2 at least, cost and life clamps.
        let low = t.offer(normal, 0x0D57, 0x66DF_8539, 1).unwrap();
        assert_eq!((low.level, low.cost, low.hp), (2, 1000, 51));
        // No row of that act and difficulty.
        assert_eq!(t.offer(HireGame { difficulty: 2, expansion: true }, 0x0D57, 1, 50), None);
        assert_eq!(activation(false, false, true), Activation::Hire);
        assert_eq!(activation(true, false, false), Activation::Confirm);
        assert_eq!(activation(false, true, true), Activation::Confirm, "a dead Expansion hireling");
        assert_eq!(activation(false, true, false), Activation::Hire, "Classic ignores the dead hireling");
        let mut s = HireState { waiting: Some((0x0D57, 60_000)), ..Default::default() };
        assert!(!s.expire(59_999));
        assert!(s.expire(60_000));
        assert!(!s.expire(60_001));
    }

    fn frame(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }

    /// 0x27 with a hire NPC queues 0x38 (3, NPC, player); another NPC queues nothing. The live fixture's NPC 9
    /// (0xAC class 0x9A, then 0x27), and the same 0xAC with the class bytes set to Kashya's 0x96 (hand-modified).
    #[test]
    fn wire_hire_list_request() {
        const LIVE: &str = d2_gs::fixtures::D2GS_LIVE;
        let s2c = |prefix: &str| frame(LIVE.lines().filter_map(|l| l.strip_prefix("s2c ")).find(|h| h.starts_with(prefix)).unwrap());
        let (spawn, talk) = (s2c("ac090000009a00"), s2c("2701090000"));
        for (class, expect) in [(0x9Au8, None), (0x96, Some("38030000000900000007000000"))] {
            let mut world = crate::world::ClientWorld::new("Sage");
            world.player_id = Some(7);
            let mut wire = super::super::Wire::new();
            let mut spawn = spawn.clone();
            spawn[5] = class;
            for f in [&spawn, &talk] {
                let (event, _) = d2_gs::d2gs::decode_world_typed(f).unwrap().unwrap();
                world.apply(&event);
                wire.on_world(&event, f, &super::super::Facts { world: &world, now_ms: 0 });
            }
            let sent: Vec<String> =
                wire.take_outgoing().iter().map(|m| m.encode().iter().map(|b| format!("{b:02x}")).collect()).collect();
            assert_eq!(sent, expect.into_iter().map(String::from).collect::<Vec<_>>(), "class {class:#x}");
            assert!(wire.take_outgoing().is_empty());
        }
    }

    /// Estimate spawned strength, life and defense for comparison only. The client uses server values.
    fn spawned_stats(t: &HireTables, expansion: bool, id: u32, level: i32) -> Option<(i32, i32, i32)> {
        let version = HireTables::version(expansion);
        let start = t.rows.iter().position(|r| r.id == id && r.version == version)?;
        let mut best: Option<&HireRow> = None;
        for r in &t.rows[start..] {
            if r.id == id && r.version == version {
                if best.is_some() && r.level > level {
                    break;
                }
                best = Some(r);
            } else if r.id > id {
                break;
            }
        }
        let r = best?;
        let ups = level - r.level;
        Some((
            (r.strength + ups * r.str_per_level / 8).max(10),
            (r.hp + ups * r.hp_per_level).max(40),
            (r.defense + ups * r.def_per_level).max(0),
        ))
    }

    /// Compare the offer with spawned stats using installed tables when `D2R_GAME_FILES` is set.
    /// Strength and life depend on the hired unit’s level bracket.
    #[test]
    fn wire_hire_roll_installed() {
        d2r_assets::gamefiles::require();
        let t = HireTables::installed().expect("installed hireling.txt and mercenaries.json");
        assert!(t.rows.iter().any(|r| r.id > CLASSIC_LAST_ID), "the D2R table has the added rows");
        let normal = HireGame { difficulty: 0, expansion: true };
        let m = t.offer(normal, 0x0D57, 0x66DF_8539, 99).unwrap();
        assert_eq!((m.row, m.level, m.dexterity, m.hire_desc.as_str()), (1, 95, 229, "strhirespecial2"));
        assert!(!m.skills.is_empty() && m.skills.len() <= 3, "{:?}", m.skills);
        // The offer (Level 3 row, 92 level-ups) against the hired unit (Level 67 row, 28 level-ups).
        assert_eq!((m.strength, m.hp, m.defense), (150, 873, 751));
        // Live 0x9E: strength 151, life 1740, defense 1360; the installed Def/Lvl 23 (1.14d: 22) gives 1388.
        assert_eq!(spawned_stats(&t, true, m.row, m.level), Some((151, 1740, 1388)));
        // Check all ten Act I Rogue offers.
        for (name, seed) in [(0x0D59u16, 0x3EE9_A575u32), (0x0D60, 0xFFD8_4D59), (0x0D7B, 0xBCFE_0C66)] {
            let o = t.offer(normal, name, seed, 99).unwrap();
            assert!(o.row <= 1 && (94..=98).contains(&o.level), "{name:#x}: {o:?}");
        }
    }
}
