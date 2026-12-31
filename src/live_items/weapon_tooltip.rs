//! Item-card physical damage. The installed base, confirmed flags and item-local lists supply the inputs.
//! Account for inferior and ethereal quality, stat ops 1 and 13 and property functions 5 and 6.
//! D2R rendering parity needs separate verification.

use crate::presentation::{HoverField, HoverQuality, HoverSocketPropertySource, ItemHover, WeaponDamage};
use d2r_assets::item_catalog::{CatalogFiles, ItemEntry, WEAPONS};
use d2r_game::skills::Tsv;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

const MODES: [(&str, &str, u16, u16); 3] = [
    ("mindam", "maxdam", 21, 22),
    ("2handmindam", "2handmaxdam", 23, 24),
    ("minmisdam", "maxmisdam", 159, 160),
];
const ENHANCED: [u16; 2] = [18, 17];
const LEVEL_MAX: [u16; 2] = [218, 219];
const STAT_COST: &str = "data/global/excel/itemstatcost.txt";

#[derive(Clone, Copy)]
struct Weapon {
    base: [Option<(i64, i64)>; 3],
}

pub(super) struct Tables {
    weapons: HashMap<String, Weapon>,
    unsupported: HashSet<u16>,
}

pub(super) fn active() -> Option<&'static Tables> {
    static TABLES: OnceLock<Option<Tables>> = OnceLock::new();
    let files = d2r_assets::gamefiles::active()?;
    TABLES.get_or_init(|| crate::classic_tables::TableView::current().load_tooltip_tables(files, Tables::load)).as_ref()
}

impl ItemHover {
    /// Static ranges are already resolved. Only a card with a positive context level
    /// can resolve a deferred maximum. Never cache that level on the item.
    pub fn weapon_damage_at(&self, level: Option<u32>) -> (WeaponDamage, [bool; 2]) {
        if self.weapon_damage == WeaponDamage::default()
            && let Some(level) = level.filter(|&n| n > 0)
            && let Some(code) = self.base_code.as_deref()
            && let HoverField::Value(lists) = &self.stats
            && lists.complete
            && (lists.base.iter().chain(&lists.runeword).any(|s| LEVEL_MAX.contains(&s.id))
                || matches!(&self.socket_properties, HoverField::Value(children)
                    if children.iter().flat_map(|child| &child.stats).any(|s| LEVEL_MAX.contains(&s.id))))
            && let Some(result) = active().and_then(|tables| tables.project(code, self, Some(level)))
        {
            return result;
        }
        (self.weapon_damage, self.one_hand_enhanced)
    }
}

impl Tables {
    pub(super) fn load(files: &dyn CatalogFiles) -> Option<Self> {
        let weapons = Tsv::parse(&files.read(WEAPONS).ok()?);
        let stats = Tsv::parse(&files.read(STAT_COST).ok()?);
        let ops = ["op stat1", "op stat2", "op stat3"];
        if !["code", "2handed", "1or2handed"].into_iter().chain(MODES.iter().flat_map(|&(min, max, _, _)| [min, max])).all(|key| weapons.has(key))
            || !["*ID", "Stat", "ValShift", "op"].into_iter().chain(ops).all(|key| stats.has(key))
        {
            return None;
        }
        let ids = ["mindamage", "maxdamage", "secondary_mindamage", "secondary_maxdamage", "item_throw_mindamage", "item_throw_maxdamage"];
        let mut unsupported = HashSet::new();
        // Require the complete stock operation for each rate. Missing or remapped
        // rows must not turn a raw coefficient into damage.
        for (id, name, op) in [(218, "item_maxdamage_perlevel", "4"), (219, "item_maxdamage_percent_perlevel", "5")] {
            let mut rows = stats.rows.iter().filter(|row| stats.get(row, "*ID").parse::<u16>() == Ok(id));
            if !rows.next().is_some_and(|row| {
                stats.get(row, "Stat") == name && stats.get(row, "op") == op
                    && stats.get(row, "op param") == "3" && stats.get(row, "op base") == "level"
                    && ops.map(|key| stats.get(row, key)) == [ids[1], ids[3], ids[5]]
            }) || rows.next().is_some() {
                unsupported.insert(id);
            }
        }
        for row in &stats.rows {
            let name = stats.get(row, "Stat");
            if !ids.contains(&name) && !ops.iter().any(|key| ids.contains(&stats.get(row, key))) {
                continue;
            }
            let id: u16 = stats.get(row, "*ID").parse().ok()?;
            if !matches!(stats.get(row, "ValShift"), "" | "0")
                || (!ids.contains(&name) && !LEVEL_MAX.contains(&id) && !(ENHANCED.contains(&id) && matches!(stats.get(row, "op"), "1" | "13")))
            {
                unsupported.insert(id);
            }
        }
        let rows = weapons.rows.iter().filter_map(|row| {
            let code = weapons.get(row, "code");
            let mut base = [None; 3];
            for (slot, (min, max, _, _)) in base.iter_mut().zip(MODES) {
                let min = number(weapons.get(row, min))?;
                let max = number(weapons.get(row, max))?;
                if min > 0 && max >= min {
                    *slot = Some((min, max));
                } else if (min, max) != (0, 0) {
                    return None;
                }
            }
            if weapons.get(row, "2handed") == "1" && weapons.get(row, "1or2handed") != "1" {
                base[0] = None;
            }
            (!code.is_empty() && base.iter().any(Option::is_some)).then(|| {
                (code.to_ascii_lowercase(), Weapon { base })
            })
        });
        Some(Self { weapons: rows.collect(), unsupported })
    }

    pub(super) fn for_item(&self, entry: &ItemEntry, hover: &ItemHover) -> Option<(WeaponDamage, [bool; 2])> {
        self.project(entry.code.as_str(), hover, None)
    }

    fn project(&self, code: &str, hover: &ItemHover, level: Option<u32>) -> Option<(WeaponDamage, [bool; 2])> {
        let weapon = self.weapons.get(code)?;
        let ethereal = hover.ethereal?;
        let lists = match &hover.stats {
            HoverField::Value(lists) if lists.complete && lists.sets.iter().all(|(_, list)| !list.iter().any(|s| self.relevant(s.id))) => Some(lists),
            HoverField::Absent if hover.identified == Some(false) => None,
            _ => return None,
        };
        let quality = hover.quality?;
        if matches!(quality, HoverQuality::Other(_)) {
            return None;
        }
        let children = match &hover.socket_properties {
            HoverField::Absent => &[][..],
            HoverField::Value(children) => children.as_slice(),
            HoverField::Unknown => return None,
        };
        let mut mods = Modifiers::default();
        if let Some(lists) = lists {
            for stat in lists.base.iter().chain(&lists.runeword) {
                mods.add(self, stat.id, stat.param, stat.value)?;
            }
        }
        for child in children {
            let mut own = Modifiers::default();
            for stat in &child.stats { own.add(self, stat.id, stat.param, stat.value)?; }
            // A jewel rolls the same flat damage for every way to strike; a table may not send all of it.
            if child.source == HoverSocketPropertySource::JewelBase && own.flat.iter().any(|flat| *flat != own.flat[0]) {
                return None;
            }
            for stat in &child.stats { mods.add(self, stat.id, stat.param, stat.value)?; }
        }
        let [flat_max, percent_max] = if mods.rates == [0; 2] {
            // A second pass must never supply unrelated missing ranges.
            if level.is_some() { return None; }
            [0; 2]
        } else {
            let level = i64::from(level?);
            [mods.rates[0].checked_mul(level)? >> 3, mods.rates[1].checked_mul(level)? >> 3]
        };
        let range = |mode: usize| {
            let mut flat = mods.flat[mode];
            flat[1] = flat[1].checked_add(flat_max)?;
            damage(weapon.base[mode], quality, ethereal, mods.percent, flat, percent_max)
        };
        let ranges = WeaponDamage { one_hand: range(0), two_hand: range(1), throw: range(2) };
        // Use the same validated totals as the physical range. Quality, ethereal scaling
        // and bonuses to other damage modes do not establish an enhanced one-hand value.
        let mut raised = [0, 1].map(|i| ranges.one_hand.is_some() && (mods.percent[i] > 0 || mods.flat[0][i] > 0));
        if percent_max != 0 && let (Some(_), Some((_, base))) = (ranges.one_hand, weapon.base[0]) {
            raised[1] |= adjusted(base, quality, ethereal, 2)?.checked_mul(percent_max)? / 100 > 0;
        }
        raised[1] |= ranges.one_hand.is_some() && flat_max > 0;
        Some((ranges, raised))
    }

    fn relevant(&self, id: u16) -> bool {
        LEVEL_MAX.contains(&id) || ENHANCED.contains(&id) || MODES.iter().any(|&(_, _, min, max)| id == min || id == max) || self.unsupported.contains(&id)
    }

    pub(super) fn flat_stat_ids(&self, code: &str, maximum: bool) -> Option<impl Iterator<Item = u16> + '_> {
        let weapon = self.weapons.get(code)?;
        Some(weapon.base.iter().zip(MODES).filter_map(move |(base, (_, _, min, max))| {
            base.map(|_| if maximum { max } else { min })
        }))
    }
}

#[derive(Default)]
struct Modifiers {
    rates: [i64; 2],
    percent: [i64; 2],
    flat: [[i64; 2]; 3],
}

impl Modifiers {
    fn add(&mut self, rules: &Tables, id: u16, param: u32, value: i64) -> Option<()> {
        if rules.unsupported.contains(&id) || (rules.relevant(id) && param != 0) {
            return None;
        }
        if let Some(i) = LEVEL_MAX.iter().position(|&stat| stat == id) {
            self.rates[i] = self.rates[i].checked_add(value)?;
        }
        if let Some(bound) = ENHANCED.iter().position(|&stat| stat == id) {
            self.percent[bound] = self.percent[bound].checked_add(value)?;
        }
        for (flat, (_, _, min, max)) in self.flat.iter_mut().zip(MODES) {
            if let Some(bound) = [min, max].iter().position(|&stat| stat == id) {
                flat[bound] = flat[bound].checked_add(value)?;
            }
        }
        Some(())
    }

}

fn number(cell: &str) -> Option<i64> {
    if cell.is_empty() { Some(0) } else { cell.parse().ok() }
}

fn adjusted(mut base: i64, quality: HoverQuality, ethereal: bool, floor: i64) -> Option<i64> {
    if quality == HoverQuality::Inferior {
        base = (base.checked_mul(3)? / 4).max(floor);
    }
    if ethereal {
        base = base.checked_mul(3)? / 2;
    }
    Some(base)
}

fn damage(
    base: Option<(i64, i64)>, quality: HoverQuality, ethereal: bool, percent: [i64; 2], flat: [i64; 2], percent_max: i64,
) -> Option<(i64, i64)> {
    let (min, max) = base?;
    let bound = |base: i64, percent: i64, flat: i64| {
        base.checked_add(base.checked_mul(percent)? / 100)?.checked_add(flat)
    };
    let min = bound(adjusted(min, quality, ethereal, 1)?, percent[0], flat[0])?;
    let base = adjusted(max, quality, ethereal, 2)?;
    // Op 5 uses the same item base as enhanced damage, with its own truncation.
    let max = bound(base, percent[1], flat[1])?.checked_add(base.checked_mul(percent_max)? / 100)?;
    (min > 0).then_some((min, max.max(min.checked_add(1)?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::{HoverSocketProperties, HoverStat, HoverStatLists};
    use d2r_assets::item_catalog::{ItemCatalog, ItemCode, ItemTable};

    struct Files(&'static str);

    impl CatalogFiles for Files {
        fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
            const BASE: &str = "name\ttype\tcode\t2handed\t1or2handed\tmindam\tmaxdam\t2handmindam\t2handmaxdam\tminmisdam\tmaxmisdam\n";
            if rel == WEAPONS {
                return Ok(format!("{BASE}Sword\tswor\t7@A\t\t\t24\t29\t\t\t\t\nPole\tpole\tpol\t1\t\t\t\t10\t20\t\t\n").into_bytes());
            }
            if rel == ItemTable::Armor.path() || rel == ItemTable::Misc.path() { return Ok(BASE.into()); }
            if rel != STAT_COST { return Err(format!("{rel}: not found")); }
            let op = self.0;
            Ok(format!("Stat\t*ID\tValShift\top\top stat1\top stat2\top stat3\n\
                maxpct\t17\t\t{op}\tmaxdamage\tsecondary_maxdamage\titem_throw_maxdamage\n\
                minpct\t18\t\t{op}\tmindamage\tsecondary_mindamage\titem_throw_mindamage\n\
                mindamage\t21\t\t\t\t\t\nmaxdamage\t22\t\t\t\t\t\nsecondary_mindamage\t23\t\t\t\t\t\nsecondary_maxdamage\t24\t\t\t\t\t\n\
                item_throw_mindamage\t159\t\t\t\t\t\nitem_throw_maxdamage\t160\t\t\t\t\t\nperlevel\t218\t\t4\tmaxdamage\t\t\n").into_bytes())
        }
        fn contains(&self, _: &str) -> bool { false }
    }

    #[test]
    fn weapon_card_level_requires_unambiguous_stock_operations() {
        struct Rates(String);
        impl CatalogFiles for Rates {
            fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
                if rel != STAT_COST { return Files("1").read(rel); }
                let base = String::from_utf8(Files("1").read(rel)?).unwrap();
                Ok(format!("{}{}", base.split("perlevel\t").next().unwrap()
                    .replacen("op stat3\n", "op stat3\top param\top base\n", 1), self.0).into_bytes())
            }
            fn contains(&self, _: &str) -> bool { false }
        }
        let row = "item_maxdamage_perlevel\t218\t\t4\tmaxdamage\tsecondary_maxdamage\titem_throw_maxdamage\t3\tlevel\n";
        let project = |raw: String, list: &[(u16, i64)], level| {
            let hover = ItemHover {
                ethereal: Some(false), identified: Some(true), quality: Some(HoverQuality::Magic),
                socket_properties: HoverField::Absent,
                stats: HoverField::Value(HoverStatLists { base: stats(list), complete: true, ..Default::default() }),
                ..Default::default()
            };
            Tables::load(&Rates(raw)).unwrap().project(ItemCode::new("7@A").unwrap().as_str(), &hover, level).and_then(|(d, _)| d.one_hand)
        };
        assert_eq!(project(row.into(), &[(218, 8)], Some(10)), Some((24, 39)));
        for bad in [String::new(), row.repeat(2), row.replace("\tlevel", "\tenergy"),
            row.replace("\t3\t", "\t2\t"), row.replace("item_throw_maxdamage", "item_throw_mindamage")] {
            assert_eq!(project(bad.clone(), &[(218, 8)], Some(10)), None);
            assert_eq!(project(bad, &[], None), Some((24, 29)));
        }
    }

    fn stats(list: &[(u16, i64)]) -> Vec<HoverStat> {
        list.iter().map(|&(id, value)| HoverStat { id, param: 0, value }).collect()
    }

    #[test]
    fn enhanced_damage_sums_every_source_as_the_server_does() {
        use HoverSocketPropertySource::{FixedTable, JewelBase};
        let shown = |op: &'static str, code: &str, own: &[(u16, i64)], fillers: &[(HoverSocketPropertySource, &[(u16, i64)])]| {
            let files = Files(op);
            let catalog = ItemCatalog::load(&files, "enUS");
            let children = fillers.iter().enumerate().map(|(i, &(source, list))| HoverSocketProperties { id: i as u32, source, stats: stats(list) }).collect::<Vec<_>>();
            let hover = ItemHover {
                ethereal: Some(false), identified: Some(true), quality: Some(HoverQuality::Magic),
                stats: HoverField::Value(HoverStatLists { base: stats(own), complete: true, ..Default::default() }),
                socket_properties: if children.is_empty() { HoverField::Absent } else { HoverField::Value(children) },
                ..Default::default()
            };
            Tables::load(&files).unwrap().for_item(catalog.resolve(&ItemCode::new(code).unwrap()).unwrap(), &hover).map(|(d, _)| (d.one_hand, d.two_hand))
        };
        let rune: (_, &[_]) = (FixedTable, &[(17, 15), (18, 15)]);
        for op in ["1", "13"] {
            assert_eq!(shown(op, "7@A", &[], &[rune]), Some((Some((27, 33)), None)));
            assert_eq!(shown(op, "7@A", &[(17, 80), (18, 80), (22, 4)], &[rune, rune]), Some((Some((50, 64)), None)));
            assert_eq!(shown(op, "pol", &[], &[rune]), Some((None, Some((11, 23)))));
        }
        let jewel = [(21, 3), (22, 5), (23, 3), (24, 5), (159, 3), (160, 5)];
        assert_eq!(shown("1", "pol", &[], &[(JewelBase, &jewel)]), Some((None, Some((13, 25)))));
        assert_eq!(shown("1", "pol", &[], &[(JewelBase, &jewel[..2])]), None, "the two-hand part was not sent");
        assert_eq!(shown("1", "7@A", &[(21, 40)], &[]), Some((Some((64, 65)), None)), "the maximum stays above the minimum");
        assert_eq!(shown("1", "7@A", &[(218, 8)], &[]), None, "depends on the wearer's level");
        assert_eq!(shown("4", "7@A", &[], &[rune]), None, "another formula");
    }
}
