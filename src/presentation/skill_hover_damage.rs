//! Connected tooltip ranges for installed Sorceress damage descriptions.
use std::collections::BTreeMap;

use d2r_game::skills::Tsv;
use d2_gs::skill_packets::{Effective, HardRank, LocalSkills};

const INFERNO: u16 = 41;
pub(super) const FIRE_WALL: u16 = 51;
pub(super) const FIRE_WALL_DPS: &str = "StrSkillFireDamageAveragePerSecond";
const SUPPORTED: [u16; 21] = [
    36, 38, 39, INFERNO, 43, 44, 45, 47, 48, 49, 50, FIRE_WALL, 52, 53, 55, 56, 57, 59, 60, 62, 64,
];
const TELEKINESIS: u16 = 43;
const SOFT_CAP: u16 = 99;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverElement {
    Fire,
    Lightning,
    Cold,
}

impl HoverElement {
    pub const ALL: [Self; 3] = [Self::Fire, Self::Lightning, Self::Cold];

    fn from_code(code: &str) -> Option<Self> {
        match code {
            "fire" => Some(Self::Fire),
            "ltng" => Some(Self::Lightning),
            "cold" => Some(Self::Cold),
            _ => None,
        }
    }

    pub(crate) fn mastery_stat(self) -> &'static str {
        match self {
            Self::Fire => "passive_fire_mastery",
            Self::Lightning => "passive_ltng_mastery",
            Self::Cold => "passive_cold_mastery",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ranks {
    hard: Option<u8>,
    effective: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillHoverInputs {
    ranks: BTreeMap<u16, Ranks>,
    mastery: [Option<i32>; HoverElement::ALL.len()],
}

impl SkillHoverInputs {
    pub fn confirmed(
        skills: &LocalSkills, mastery: impl FnOnce() -> [Option<i32>; HoverElement::ALL.len()],
    ) -> Option<Self> {
        Self::confirmed_with_ranks(skills, &[], mastery)
    }

    /// Use computed effective skill ranks when `0x94` hard ranks exist without a
    /// current `0x21` update (`D2R_SKILL_LEVEL_BONUS=0` disables).
    pub fn confirmed_with_ranks(
        skills: &LocalSkills,
        effective_ranks: &[(u16, u16)],
        mastery: impl FnOnce() -> [Option<i32>; HoverElement::ALL.len()],
    ) -> Option<Self> {
        if !skills.list_received() {
            return None;
        }
        let bonus_on = std::env::var("D2R_SKILL_LEVEL_BONUS").as_deref() != Ok("0");
        let ranks: BTreeMap<_, _> = skills.skills().map(|(id, state)| {
            let hard = match state.hard {
                HardRank::Known(rank) => Some(rank),
                _ => None,
            };
            let effective = match state.effective() {
                Effective::Exact(rank) if (1..=SOFT_CAP).contains(&rank) => Some(rank),
                _ if bonus_on => effective_ranks
                    .iter()
                    .find(|&&(k, _)| k == id)
                    .map(|&(_, r)| r)
                    .filter(|rank| (1..=SOFT_CAP).contains(rank)),
                _ => None,
            };
            (id, Ranks { hard, effective })
        }).collect();
        SUPPORTED.iter().any(|id| ranks.get(id).is_some_and(|rank| rank.effective.is_some()))
            .then(|| Self { ranks, mastery: mastery() })
    }

    fn hard(&self, id: u16) -> Option<u8> {
        // A complete local list establishes zero for an absent skill. A present ambiguous
        // or unpublished entry still has unknown hard points.
        self.ranks.get(&id).map_or(Some(0), |ranks| ranks.hard)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkillHoverDamageRow<'a> {
    /// One-based slot of the stat row in skilldesc.txt.
    pub order: u8,
    pub key: &'a str,
    pub bounds: [u32; 2],
}

#[derive(Debug, Default)]
pub(crate) struct SkillHoverDamageTable {
    skills: BTreeMap<u16, ElementalDamage>,
}

#[derive(Debug)]
struct ElementalDamage {
    element: HoverElement,
    order: u8,
    text_key: String,
    display_multiplier: u8,
    hit_shift: u8,
    base: [u16; 2],
    by_level: [[u16; 5]; 2],
    synergies: Vec<HardSynergy>,
}

#[derive(Debug)]
pub(super) struct HardSynergy {
    id: u16,
    cap: u8,
    percent: u16,
}

impl HardSynergy {
    fn named(skills: &Tsv, name: &str, percent: u16) -> Option<Self> {
        let row = only(skills.rows.iter().filter(|row| skills.get(row, "skill") == name && skills.get(row, "charclass") == "sor"))?;
        let id_text = skills.get(row, "*Id");
        only(skills.rows.iter().filter(|row| skills.get(row, "*Id") == id_text))?;
        Some(Self {
            id: id_text.parse().ok()?,
            cap: skills.get(row, "maxlvl").parse().ok().filter(|&value| value > 0)?,
            percent,
        })
    }

    pub(super) fn total(terms: &[Self], hard: impl Fn(u16) -> Option<u8>) -> Option<i64> {
        terms.iter().try_fold(0, |sum, term| {
            let rank = hard(term.id).filter(|&rank| rank <= term.cap)?;
            Some(sum + i64::from(rank) * i64::from(term.percent))
        })
    }
}

/// 3.3.93847 compiles this exact unmatched-open cell into a weighted sum.
/// Restrict this interpretation to the validated skills.txt row.
pub(super) fn fire_wall_synergy(skills: &Tsv, row: &[String]) -> Option<[HardSynergy; 2]> {
    let field = |key| skills.get(row, key);
    if (field("*Id"), field("skill"), field("charclass"), field("EType")) != ("51", "Fire Wall", "sor", "fire")
        || field("EDmgSymPerCalc") != "(skill('Warmth'.blvl)*par8+skill('Inferno'.blvl)*par7"
    {
        return None;
    }
    only(skills.rows.iter().filter(|row| skills.get(row, "*Id") == "51"))?;
    let warmth = HardSynergy::named(skills, "Warmth", field("Param8").parse().ok()?)?;
    let inferno = HardSynergy::named(skills, "Inferno", field("Param7").parse().ok()?)?;
    ((warmth.id, inferno.id) == (37, INFERNO)).then_some([warmth, inferno])
}

fn only<'a, T>(mut values: impl Iterator<Item = &'a T>) -> Option<&'a T> {
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

impl SkillHoverDamageTable {
    pub(crate) fn parse(skills: &Tsv, desc: &Tsv) -> Self {
        Self {
            skills: SUPPORTED.into_iter()
                .filter_map(|id| Some((id, ElementalDamage::parse(id, skills, desc)?)))
                .collect(),
        }
    }

    pub(crate) fn row(&self, skill: u16, input: &SkillHoverInputs) -> Option<SkillHoverDamageRow<'_>> {
        let damage = self.skills.get(&skill)?;
        let effective = input.ranks.get(&skill)?.effective?;
        let mastery = input.mastery[damage.element as usize]?;
        Some(SkillHoverDamageRow {
            order: damage.order,
            key: &damage.text_key,
            bounds: damage.range(effective, mastery, |id| input.hard(id))?,
        })
    }
}

impl ElementalDamage {
    fn parse(id: u16, skills: &Tsv, desc: &Tsv) -> Option<Self> {
        let id_text = id.to_string();
        let row = only(skills.rows.iter().filter(|row| skills.get(row, "*Id") == id_text))?;
        let skill = |column: &str| skills.get(row, column);
        if skill("charclass") != "sor"
            || !["SrcDam", "MinDam", "MaxDam"].into_iter()
                .all(|column| skills.has(column) && matches!(skill(column), "" | "0"))
        {
            return None;
        }
        let element = HoverElement::from_code(skill("EType"))?;
        let (min_operand, max_operand, display_multiplier) = match id {
            INFERNO if element == HoverElement::Fire => ("enms*12/256", "exms*12/256", 12),
            FIRE_WALL if element == HoverElement::Fire => ("enms*25*3/256", "exms*25*3/256", 75),
            INFERNO | FIRE_WALL => return None,
            _ => ("enma", "exma", 1),
        };
        let synergies = match id {
            FIRE_WALL => Vec::from(fire_wall_synergy(skills, row)?),
            TELEKINESIS if skill("EDmgSymPerCalc").is_empty() => Vec::new(),
            _ => hard_synergies(skills, skill("EDmgSymPerCalc"), skill("Param8").parse().ok()?)?,
        };
        let descriptor = skill("skilldesc");
        if descriptor.is_empty() {
            return None;
        }
        let row = only(desc.rows.iter().filter(|row| desc.get(row, "skilldesc") == descriptor))?;
        let mut supported = (1..=6u8).filter_map(|i| {
            let line = |column| desc.get(row, &format!("{column}{i}"));
            (line("descline") == "75" && line("desccalca") == min_operand && line("desccalcb") == max_operand
                && !line("desctexta").is_empty() && line("desctextb").is_empty())
                .then(|| (i, line("desctexta").to_owned()))
        });
        let (order, text_key) = supported.next()?;
        if supported.next().is_some() {
            return None;
        }

        if id == FIRE_WALL && (order != 3 || text_key != FIRE_WALL_DPS) {
            return None;
        }
        let mut by_level = [[0; 5]; 2];
        for (numbers, prefix) in by_level.iter_mut().zip(["EMinLev", "EMaxLev"]) {
            for (i, cell) in numbers.iter_mut().enumerate() {
                *cell = skill(&format!("{prefix}{}", i + 1)).parse().ok()?;
            }
        }
        Some(Self {
            element, order, text_key, display_multiplier, by_level, synergies,
            hit_shift: skill("HitShift").parse().ok().filter(|&shift| shift <= 8)?,
            base: [skill("EMin").parse().ok()?, skill("EMax").parse().ok()?],
        })
    }

    fn range(&self, rank: u16, mastery: i32, hard: impl Fn(u16) -> Option<u8>) -> Option<[u32; 2]> {
        let synergy = HardSynergy::total(&self.synergies, hard)?;
        let mut result = [0; 2];
        for (i, value) in result.iter_mut().enumerate() {
            let mut level_damage = i64::from(self.base[i]);
            let mut lower = 1;
            for (upper, add) in [8, 16, 22, 28, SOFT_CAP].into_iter().zip(self.by_level[i]) {
                let levels = rank.min(upper).saturating_sub(lower);
                level_damage += i64::from(levels) * i64::from(add);
                lower = upper;
            }
            let mut q8 = level_damage << self.hit_shift;
            // The legacy elemental minimum omits the synergy for a one-point minimum
            // with a zero first increment. Mastery applies to both bounds after synergy.
            if i == 1 || q8 > 256 || self.by_level[i][0] > 0 {
                q8 += q8 * synergy / 100;
            }
            let mastery_q8 = q8.checked_mul(i64::from(mastery))? / 100;
            let display_q8 = q8.checked_add(mastery_q8)?.checked_mul(i64::from(self.display_multiplier))?;
            *value = u32::try_from(display_q8 >> 8).ok()?;
        }
        (result[0] <= result[1]).then_some(result)
    }
}

/// The installed group is a parenthesized sum of named hard ranks multiplied by Param8.
fn hard_synergies(skills: &Tsv, formula: &str, percent: u16) -> Option<Vec<HardSynergy>> {
    let formula = formula.trim_matches('"');
    let terms = formula.strip_suffix("par8")?.trim_end().strip_suffix('*')?.trim_end()
        .strip_prefix('(')?.strip_suffix(')')?;
    let mut result = Vec::new();
    for term in terms.split('+') {
        let name = term.trim().strip_prefix("skill('")?.strip_suffix("'.blvl)")?;
        let dependency = HardSynergy::named(skills, name, percent)?;
        if result.iter().any(|prior: &HardSynergy| prior.id == dependency.id) {
            return None;
        }
        result.push(dependency);
    }
    if result.len() > 5 {
        return None;
    }
    Some(result)
}

#[cfg(test)]
mod tests;
