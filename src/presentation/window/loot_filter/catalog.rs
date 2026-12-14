//! Installed item selectors. Category identifiers are also the native profile selectors.
use d2r_assets::item_catalog::{ITEMTYPES, ItemTable};
use d2r_game::skills::Tsv;
use d2r_ui::assets::{Assets, Files, GameReader};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Group {
    pub code: String,
    pub name: String,
    pub equipment: bool,
    pub children: Vec<Category>,
}

#[derive(Clone, Debug)]
pub struct Category {
    pub code: String,
    pub name: String,
    pub rows: Vec<[Option<Cell>; 3]>,
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub code: String,
    pub name: String,
}

struct Base {
    cell: Cell,
    level: u32,
    tiers: [String; 3],
    kind: usize,
    grade: usize,
}

type Row = [Option<Cell>; 3];

fn rows(code: &str, mut bases: Vec<Base>, quality: bool, columns: usize) -> Vec<Row> {
    if quality {
        // Keep file order on ties. Exceptional and elite levels can have a
        // different ordering, so follow the normal record's links for both.
        bases.sort_by_key(|b| b.level);
        let cells: HashMap<_, _> = bases.iter().map(|b| (&b.cell.code, &b.cell)).collect();
        return bases
            .iter()
            .filter(|b| b.cell.code == b.tiers[0])
            .map(|b| {
                b.tiers
                    .each_ref()
                    .map(|key| cells.get(key).copied().cloned())
            })
            .collect();
    }
    // Fill down columns in item-type order. Keep whole gem grades in
    // each column so that a family stays on the same row across grades.
    let mut height = bases.len().div_ceil(columns);
    match code {
        "potis" => bases.sort_by_key(|b| b.kind),
        "gems" => {
            bases.sort_by_key(|b| (b.grade, b.kind));
            let families = bases
                .iter()
                .take_while(|b| b.grade == bases[0].grade)
                .count();
            if families > 0 {
                height = height.next_multiple_of(families);
            }
        }
        _ => {}
    }
    let mut result: Vec<Row> = vec![Default::default(); height];
    for (i, b) in bases.into_iter().enumerate() {
        result[i % height][i / height] = Some(b.cell);
    }
    result
}

pub fn load(assets: &Assets) -> Result<Vec<Group>, String> {
    let files = GameReader::new()?;
    let table = |path| files.read(path).map(|bytes| Tsv::parse(&bytes));
    let categories = table("data/global/excel/itemuicategories.txt")?;
    let types = table(ITEMTYPES)?;
    let by_type: HashMap<_, _> = types
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| (types.get(r, "Code"), (i, types.get(r, "UICategory"))))
        .collect();
    let mut extra = HashMap::new();
    for file in ["item-runes", "item-nameaffixes", "item-modifiers"] {
        let path = format!("data/local/lng/strings/{file}.json");
        let bytes = files.read(&path)?;
        let entries: Vec<serde_json::Value> =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                .map_err(|e| format!("{path}: {e}"))?;
        for entry in entries {
            if let (Some(key), Some(name)) = (entry["Key"].as_str(), entry["enUS"].as_str()) {
                extra
                    .entry(key.to_owned())
                    .or_insert_with(|| name.to_owned());
            }
        }
    }
    let name = |key: &str| {
        assets
            .strings
            .get(key)
            .or_else(|| extra.get(key))
            .cloned()
            .unwrap_or_else(|| key.into())
    };
    let mut items: HashMap<String, Vec<Base>> = HashMap::new();
    for source in [ItemTable::Armor, ItemTable::Weapons, ItemTable::Misc] {
        let t = table(source.path())?;
        for row in &t.rows {
            let get = |field| t.get(row, field);
            let code = get("code");
            let (kind, inherited) = by_type
                .get(get("type"))
                .copied()
                .unwrap_or((usize::MAX, ""));
            let category = match get("UICatOverride") {
                "" => inherited,
                value => value,
            };
            if code.is_empty()
                || !matches!(get("quest"), "" | "0")
                || matches!(category, "" | "Null" | "dns")
            {
                continue;
            }
            items.entry(category.into()).or_default().push(Base {
                cell: Cell {
                    code: code.into(),
                    name: name(get("namestr")),
                },
                level: get("level").parse().unwrap_or_default(),
                tiers: ["normcode", "ubercode", "ultracode"].map(|field| get(field).to_owned()),
                kind,
                grade: by_type.get(get("type2")).map_or(usize::MAX, |v| v.0),
            });
        }
    }
    let mut groups = Vec::new();
    for root in &categories.rows {
        let parent = categories.get(root, "Name");
        if categories.get(root, "ParentCategory") != "Null" {
            continue;
        }
        let mut children = Vec::new();
        for row in &categories.rows {
            if categories.get(row, "ParentCategory") != parent {
                continue;
            }
            let code = categories.get(row, "Name");
            let Some(bases) = items.remove(code) else {
                continue;
            };
            let quality = categories.get(row, "QualityFilter") == "1";
            let columns = categories
                .get(row, "NumColumns")
                .parse::<usize>()
                .unwrap_or(3)
                .clamp(1, 3);
            children.push(Category {
                code: code.into(),
                name: name(code),
                rows: rows(code, bases, quality, columns),
            });
        }
        if !children.is_empty() {
            groups.push(Group {
                code: parent.into(),
                name: name(parent),
                equipment: categories.get(root, "isEquipment") == "1",
                children,
            });
        }
    }
    if groups.is_empty() {
        return Err("No installed loot filter categories".into());
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn codes(row: &Row) -> [&str; 3] {
        row.each_ref()
            .map(|cell| cell.as_ref().map_or("", |c| c.code.as_str()))
    }

    #[test]
    fn installed_filter_catalog() {
        d2r_assets::gamefiles::require();
        let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
        let groups = load(&assets).unwrap();
        let roots: Vec<_> = groups
            .iter()
            .map(|g| (g.code.as_str(), g.equipment))
            .collect();
        assert_eq!(
            roots,
            [
                ("armo", true),
                ("weap", true),
                ("acce", true),
                ("misc", false)
            ]
        );
        let mut seen = HashSet::new();
        for group in &groups {
            for category in &group.children {
                assert_ne!(category.name, category.code);
                for cell in category.rows.iter().flatten().flatten() {
                    assert!(seen.insert(&cell.code), "duplicate {}", cell.code);
                    assert_ne!(cell.name, cell.code);
                    assert!(!cell.name.is_empty());
                }
            }
        }
        let category = |group: usize, code: &str| {
            groups[group]
                .children
                .iter()
                .find(|c| c.code == code)
                .unwrap()
        };
        let amazon = &category(1, "amazo").rows;
        assert_eq!(
            amazon.iter().map(codes).collect::<Vec<_>>(),
            [
                ["am1", "am6", "amb"],
                ["am3", "am8", "amd"],
                ["am5", "ama", "amf"],
                ["am2", "am7", "amc"],
                ["am4", "am9", "ame"],
            ]
        );
        assert_eq!(
            amazon[0]
                .each_ref()
                .map(|c| c.as_ref().unwrap().name.as_str()),
            ["Stag Bow", "Ashwood Bow", "Matriarchal Bow"]
        );
        let shields = &category(0, "shlds").rows;
        assert_eq!(codes(&shields[3]), ["spk", "xpk", "upk"]);
        assert_eq!(codes(&shields[4]), ["kit", "xit", "uit"]);
        for code in ["barbh", "druid", "palad", "necro", "warlo"] {
            assert_eq!(
                category(0, code).rows.iter().flatten().flatten().count(),
                15
            );
        }
        assert_eq!(codes(&category(0, "warlo").rows[0]), ["wa1", "wa6", "wab"]);
        assert_eq!(
            category(0, "circl").rows.iter().flatten().flatten().count(),
            4
        );
        assert_eq!(
            category(3, "potis")
                .rows
                .iter()
                .map(codes)
                .collect::<Vec<_>>(),
            [
                ["hp1", "mp1", "rvs"],
                ["hp2", "mp2", "rvl"],
                ["hp3", "mp3", "vps"],
                ["hp4", "mp4", "yps"],
                ["hp5", "mp5", "wms"],
            ]
        );
        let gems = &category(3, "gems").rows;
        assert_eq!(gems.iter().flatten().flatten().count(), 35);
        assert_eq!(codes(&gems[0]), ["gcv", "gsv", "gpv"]);
        assert_eq!(codes(&gems[1]), ["gcw", "gsw", "gpw"]);
        assert_eq!(codes(&gems[2]), ["gcg", "gsg", "gpg"]);
        assert_eq!(gems[1][1].as_ref().unwrap().name, "Diamond");
        assert_eq!(
            category(3, "runes").rows[0][0].as_ref().unwrap().name,
            "El Rune"
        );
    }
}
