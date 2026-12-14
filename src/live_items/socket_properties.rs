//! Socket children supply separate presentation inputs. The packet carries individual base and
//! runeword lists. Track socket custody independently of the merged stat total.

use super::{LiveItem, LiveItems, OwnStats, weapon_tooltip};
use crate::presentation::{HoverField, HoverSocketProperties, HoverSocketPropertySource, HoverSocketSlot, HoverStat, ItemHover};
use d2r_assets::item_catalog::{CatalogFiles, ItemEntry, ItemTable};
use d2r_game::skills::Tsv;
use d2_items::item_stats::{ItemStats, StatListKind};
use std::collections::HashMap;
use std::sync::OnceLock;

const POISON: [u16; 3] = [57, 58, 59];

struct Tables {
    apply_types: HashMap<(ItemTable, String), usize>,
    fillers: HashMap<String, [Option<Vec<Effect>>; 3]>,
}

#[derive(Clone, Copy)]
enum Effect {
    Stat(u16, i64),
    WeaponFlat { maximum: bool, value: i64 },
    WeaponPercent(i64),
}

pub(super) fn project(items: &LiveItems, item: &LiveItem, entry: &ItemEntry, hover: &ItemHover) -> HoverField<Vec<HoverSocketProperties>> {
    let (HoverField::Value(sockets), HoverField::Value(slots)) = (&hover.sockets, &hover.socket_items) else {
        return if matches!(hover.sockets, HoverField::Absent) { HoverField::Absent } else { HoverField::Unknown };
    };
    if slots.len() != usize::from(sockets.total) || sockets.filled > sockets.total {
        return HoverField::Unknown;
    }
    if !items.socket_children_current(item.id) {
        return HoverField::Unknown;
    }
    let filled = usize::from(sockets.filled);
    if !slots[..filled].iter().all(|slot| matches!(slot, HoverSocketSlot::Filled(_)))
        || !slots[filled..].iter().all(|slot| *slot == HoverSocketSlot::Empty)
    {
        return HoverField::Unknown;
    }
    if filled == 0 {
        return HoverField::Absent;
    }
    // Only the configured classic writer has qualified separate raw-list custody. An installed-column stream
    // can already carry combined values. For it, keep the parent display as received.
    if !items.stat_tables.as_ref().is_some_and(|tables| tables.server)
        || hover.identified != Some(true)
        || !matches!(&hover.stats, HoverField::Value(lists) if lists.complete)
    {
        return HoverField::Unknown;
    }
    let projection = || {
        let tables = active()?;
        let totals = items.absolute_item_stats.get(&item.id);
        let poison_total = totals.is_some_and(|keys| POISON.iter().any(|&id| keys.contains(&(id, 0))));
        slots[..filled].iter().map(|slot| {
            let HoverSocketSlot::Filled(filler) = slot else { return None };
            let child = items.get(filler.id)?;
            let child_entry = items.entry(child)?;
            if child.flags.is_none_or(|flags| flags.socketed()) { return None; }
            let (source, mut stats) = if child_entry.is_type("rune") || child_entry.is_type("gem") {
                if !matches!(child.own_stats(), OwnStats::Nothing) {
                    return None;
                }
                (HoverSocketPropertySource::FixedTable, tables.fixed(entry, child_entry.code.as_str())?)
            } else if child_entry.is_type("jewl") && child.flags.is_some_and(|flags| flags.identified()) {
                if items.absolute_item_stats.contains_key(&child.id) {
                    return None;
                }
                let stats = match child.own_stats() {
                    OwnStats::Lists(lists) => jewel_base(lists)?,
                    OwnStats::Nothing => Vec::new(),
                    _ => return None,
                };
                (HoverSocketPropertySource::JewelBase, stats)
            } else {
                return None;
            };
            if let Some(keys) = totals {
                // Absolute host receipts already cover those stat keys. Keep the poison triplet atomic.
                stats.retain(|stat| !keys.contains(&(stat.id, stat.param)) && !(poison_total && POISON.contains(&stat.id)));
            }
            Some(HoverSocketProperties { id: child.id, source, stats })
        }).collect::<Option<Vec<_>>>()
    };
    projection().map_or(HoverField::Unknown, HoverField::Value)
}

/// A loose filler's mods without a parent: flat weapon damage is the item's own minimum / maximum damage and the
/// weapon percent its enhanced damage pair.
pub(super) fn loose(code: &str) -> Option<[Vec<HoverStat>; 3]> {
    let sets = active()?.fillers.get(code)?;
    let mut out: [Vec<HoverStat>; 3] = Default::default();
    for (stats, effects) in out.iter_mut().zip(sets) {
        let mut push = |id, value| if value != 0 { stats.push(HoverStat { id, param: 0, value }); };
        for &effect in effects.as_ref()? {
            match effect {
                Effect::Stat(id, value) => push(id, value),
                Effect::WeaponFlat { maximum, value } => push(if maximum { 22 } else { 21 }, value),
                Effect::WeaponPercent(value) => {
                    push(17, value);
                    push(18, value);
                }
            }
        }
    }
    Some(out)
}

fn active() -> Option<&'static Tables> {
    static TABLES: OnceLock<Option<Tables>> = OnceLock::new();
    let files = d2r_assets::gamefiles::active()?;
    TABLES.get_or_init(|| crate::classic_tables::TableView::current().load_tooltip_tables(files, Tables::load)).as_ref()
}

impl Tables {
    fn load(files: &dyn CatalogFiles) -> Option<Self> {
        let read = |path| files.read(path).ok().map(|bytes| Tsv::parse(&bytes));
        let mut apply_types = HashMap::new();
        for kind in [ItemTable::Weapons, ItemTable::Armor, ItemTable::Misc] {
            let table = read(kind.path())?;
            if !table.has("code") || !table.has("gemapplytype") { return None; }
            for row in &table.rows {
                let code = table.get(row, "code");
                if !code.is_empty() && let Some(n @ 0..=2) = number(table.get(row, "gemapplytype")) {
                    apply_types.insert((kind, code.to_owned()), n as usize);
                }
            }
        }
        let stats = read("data/global/excel/itemstatcost.txt")?;
        let props = read("data/global/excel/properties.txt")?;
        let gems = read("data/global/excel/gems.txt")?;
        if !["Stat", "*ID"].iter().all(|key| stats.has(key)) || !props.has("code") || !gems.has("code") { return None; }
        let stat_ids: HashMap<_, _> = stats.rows.iter().filter_map(|row| {
            Some((stats.get(row, "Stat"), stats.get(row, "*ID").parse::<u16>().ok()?))
        }).collect();
        let prop_rows: HashMap<_, _> = props.rows.iter().map(|row| (props.get(row, "code"), row)).collect();
        let prop_cols: Vec<_> = (1..=7).map(|i| [format!("func{i}"), format!("stat{i}"), format!("set{i}"), format!("val{i}")]).collect();
        let apply_cols = ["weapon", "helm", "shield"].map(|kind| (1..=3).map(|i| {
            ["Code", "Param", "Min", "Max"].map(|field| format!("{kind}Mod{i}{field}"))
        }).collect::<Vec<_>>());
        if !prop_cols.iter().flatten().all(|key| props.has(key)) || !apply_cols.iter().flatten().flatten().all(|key| gems.has(key)) {
            return None;
        }
        let read_effects = |row: &[String], cols: &[[String; 4]]| {
            let mut effects = Vec::new();
            for [code, param, min, max] in cols {
                let code = gems.get(row, code);
                if code.is_empty() { continue; }
                let args = PropertyArgs {
                    param: number(gems.get(row, param))?, min: number(gems.get(row, min))?, max: number(gems.get(row, max))?,
                };
                let prop = prop_rows.get(code)?;
                // One Tal property supplies all three stats. An Emerald supplies three
                // fixed function-1 rows, with exactly one poison max write on the child.
                let expected_poison: &[(u16, i64)] = match code {
                    "dmg-pois" => &[(57, 15), (58, 16), (59, 17)],
                    "pois-min" => &[(57, 1)],
                    "pois-max" => &[(58, 1)],
                    "pois-len" => &[(59, 1)],
                    _ => &[],
                };
                let mut previous = None;
                let start = effects.len();
                for [func, stat, set, val] in &prop_cols {
                    let func = number(props.get(prop, func))?;
                    let stat = props.get(prop, stat);
                    if func == 0 && stat.is_empty() { continue; }
                    if number(props.get(prop, set))? != 0 || number(props.get(prop, val))? != 0 { return None; }
                    let id = stat_ids.get(stat).copied();
                    let effect = args.effect(func, id, stat.is_empty(), previous)?;
                    if let Some(&(id, function)) = expected_poison.get(effects.len() - start) {
                        if func != function || !matches!(effect, Effect::Stat(actual, value) if actual == id && value > 0) {
                            return None;
                        }
                    } else if !expected_poison.is_empty() || matches!(effect, Effect::Stat(57..=59, _)) {
                        return None;
                    }
                    previous = match effect { Effect::Stat(_, v) => Some(v), _ => None };
                    effects.push(effect);
                }
                let count = effects.len() - start;
                if count == 0 || (!expected_poison.is_empty() && count != expected_poison.len()) {
                    return None;
                }
            }
            Some(effects)
        };
        let fillers = gems.rows.iter().filter_map(|row| {
            let code = gems.get(row, "code");
            (!code.is_empty()).then(|| (code.to_owned(), std::array::from_fn(|i| read_effects(row, &apply_cols[i]))))
        }).collect();
        Some(Self { apply_types, fillers })
    }

    fn fixed(&self, parent: &ItemEntry, child: &str) -> Option<Vec<HoverStat>> {
        let apply = *self.apply_types.get(&(parent.table, parent.code.as_str().to_owned()))?;
        let effects = self.fillers.get(child)?[apply].as_ref()?;
        let mut stats = Vec::new();
        let mut push = |id, value| if value != 0 { stats.push(HoverStat { id, param: 0, value }); };
        for &effect in effects {
            match effect {
                Effect::Stat(id, value) => push(id, value),
                Effect::WeaponFlat { maximum, value } => {
                    if parent.table != ItemTable::Weapons || apply != 0 { return None; }
                    for id in weapon_tooltip::active()?.flat_stat_ids(parent.code.as_str(), maximum)? { push(id, value); }
                }
                Effect::WeaponPercent(value) => {
                    if parent.table != ItemTable::Weapons || apply != 0 { return None; }
                    let rules = weapon_tooltip::active()?;
                    // Property 7 uses the installed melee maximum to choose ED or the +1 maximum fallback.
                    if rules.melee_max(parent.code.as_str())?.checked_mul(value)? / 100 > 0 {
                        for id in [17, 18] { push(id, value); }
                    } else {
                        for id in rules.flat_stat_ids(parent.code.as_str(), true)? { push(id, 1); }
                    }
                }
            }
        }
        Some(stats)
    }
}

#[derive(Clone, Copy)]
struct PropertyArgs { param: i64, min: i64, max: i64 }

impl PropertyArgs {
    fn fixed(self) -> Option<i64> { (self.min == self.max).then_some(self.min) }

    fn effect(self, func: i64, id: Option<u16>, implicit: bool, previous: Option<i64>) -> Option<Effect> {
        // Property functions 1-3, 5-8, 15-17 and 20. Use fixed values and explicit damage endpoints only.
        match (func, self.param, implicit) {
            (5 | 6, 0, true) => self.fixed().filter(|&value| value > 0).map(|value| Effect::WeaponFlat { maximum: func == 6, value }),
            (7, 0, true) => self.fixed().filter(|&value| value > 0).map(Effect::WeaponPercent),
            (20, 0, true) => Some(Effect::Stat(152, 1)),
            (1 | 2 | 8, 0, false) => Some(Effect::Stat(id?, self.fixed()?)),
            (3, 0, false) => Some(Effect::Stat(id?, previous.filter(|&v| v != 0).or_else(|| self.fixed())?)),
            (15, _, false) if matches!(id, Some(48 | 50 | 54 | 57)) => Some(Effect::Stat(id?, self.min)),
            (16, _, false) if matches!(id, Some(49 | 51 | 55 | 58)) => Some(Effect::Stat(id?, self.max)),
            (17, frames, false) if frames > 0 && matches!(id, Some(56 | 59)) => Some(Effect::Stat(id?, frames)),
            _ => None,
        }
    }
}

fn number(cell: &str) -> Option<i64> {
    if cell.is_empty() { Some(0) } else { cell.parse().ok() }
}

fn jewel_base(lists: &ItemStats) -> Option<Vec<HoverStat>> {
    let [base] = lists.lists.as_slice() else { return None };
    if base.kind != StatListKind::Base { return None; }
    Some(base.stats.iter().map(|stat| HoverStat { id: stat.id, param: stat.param, value: stat.value }).collect())
}
