//! The installed table names a scene may use (monstats `Id`, objects `Class` then `Name`, skills `skill`, levels
//! `Act`). The client reads them from its game files and hands them to the stand-in server as a names file
//! (`stage-names.json`, [`Tables::to_json`]); a server started on its own reads the four TSV files from a folder.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::scene::Names;

/// The four excel tables a scene resolves names in, relative to the game files' root.
pub const TABLE_FILES: [&str; 4] =
    ["data/global/excel/monstats.txt", "data/global/excel/objects.txt", "data/global/excel/skills.txt", "data/global/excel/levels.txt"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tables {
    monsters: HashMap<String, u16>,
    objects: HashMap<String, u16>,
    skills: HashMap<String, u16>,
    acts: HashMap<u16, u8>,
}

impl Tables {
    /// name -> id of a TSV: the name column, the id column (else the data row index).
    fn table(text: &str, name_cols: &[&str], id_cols: &[&str]) -> HashMap<String, u16> {
        let mut lines = text.lines();
        let Some(header) = lines.next() else { return Default::default() };
        let cols: Vec<&str> = header.split('\t').collect();
        let find = |names: &[&str]| names.iter().find_map(|n| cols.iter().position(|c| c.trim().eq_ignore_ascii_case(n)));
        let (Some(name), id) = (find(name_cols), find(id_cols)) else { return Default::default() };
        let mut out = HashMap::new();
        for (row, line) in lines.enumerate() {
            let f: Vec<&str> = line.split('\t').collect();
            let key = f.get(name).map(|s| s.trim()).unwrap_or_default();
            let value = match id {
                Some(i) => f.get(i).and_then(|s| s.trim().parse().ok()),
                None => u16::try_from(row).ok(),
            };
            if let (false, Some(v)) = (key.is_empty(), value) {
                out.entry(key.to_ascii_lowercase()).or_insert(v);
            }
        }
        out
    }

    /// The tables from their TSV texts; an empty text leaves its names unresolved.
    pub fn parse(monstats: &str, objects: &str, skills: &str, levels: &str) -> Self {
        let acts = Self::table(levels, &["Id"], &["Act"]).into_iter().filter_map(|(id, act)| Some((id.parse().ok()?, u8::try_from(act).ok()?))).collect();
        // objects.txt `Class` is unique (TownPortal, StoneAlpha, Fountain5); `Name` repeats (Door, Shrine): the first
        // row of a repeated name answers.
        let mut by_class = Self::table(objects, &["Class"], &["*ID", "Id"]);
        for (k, v) in Self::table(objects, &["Name"], &["*ID", "Id"]) {
            by_class.entry(k).or_insert(v);
        }
        Self {
            monsters: Self::table(monstats, &["Id"], &["hcIdx", "*hcIdx"]),
            objects: by_class,
            skills: Self::table(skills, &["skill"], &["*Id", "Id"]),
            acts,
        }
    }

    /// The four TSV files from a folder: `<dir>/monstats.txt ...`, or the game-files layout
    /// `<dir>/data/global/excel/monstats.txt ...` (an extracted mirror). A missing file is an error.
    pub fn read_dir(dir: &Path) -> Result<Self, String> {
        let flat = dir.join("monstats.txt").is_file();
        let read = |rel: &str| {
            let p = if flat { dir.join(Path::new(rel).file_name().unwrap_or_default()) } else { dir.join(rel) };
            std::fs::read(&p).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("{}: {e}", p.display()))
        };
        Ok(Self::parse(&read(TABLE_FILES[0])?, &read(TABLE_FILES[1])?, &read(TABLE_FILES[2])?, &read(TABLE_FILES[3])?))
    }

    /// The names file the client writes for the server.
    pub fn to_json(&self) -> Value {
        let names = |m: &HashMap<String, u16>| Value::Object(m.iter().map(|(k, v)| (k.clone(), Value::from(*v))).collect::<Map<_, _>>());
        serde_json::json!({
            "stage_names": 1,
            "monsters": names(&self.monsters),
            "objects": names(&self.objects),
            "skills": names(&self.skills),
            "acts": Value::Object(self.acts.iter().map(|(k, v)| (k.to_string(), Value::from(*v))).collect::<Map<_, _>>()),
        })
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("names JSON: {e}"))?;
        if v.get("stage_names").and_then(Value::as_u64) != Some(1) {
            return Err("names JSON: stage_names must be 1".into());
        }
        let names = |key: &str| -> Result<HashMap<String, u16>, String> {
            let o = v.get(key).and_then(Value::as_object).ok_or_else(|| format!("names JSON: {key} is not an object"))?;
            o.iter()
                .map(|(k, n)| Ok((k.to_ascii_lowercase(), n.as_u64().and_then(|n| u16::try_from(n).ok()).ok_or_else(|| format!("names JSON: {key}.{k} is not a row"))?)))
                .collect()
        };
        let acts = names("acts")?
            .into_iter()
            .map(|(k, a)| Ok((k.parse::<u16>().map_err(|_| format!("names JSON: acts key {k:?}"))?, u8::try_from(a).map_err(|_| format!("names JSON: act {a}"))?)))
            .collect::<Result<_, String>>()?;
        Ok(Self { monsters: names("monsters")?, objects: names("objects")?, skills: names("skills")?, acts })
    }

    /// True when no table had a row (the tables were not found).
    pub fn is_empty(&self) -> bool {
        self.monsters.is_empty() && self.objects.is_empty() && self.skills.is_empty() && self.acts.is_empty()
    }
}

impl Names for Tables {
    fn monster(&self, name: &str) -> Option<u16> {
        self.monsters.get(&name.to_ascii_lowercase()).copied()
    }
    fn object(&self, name: &str) -> Option<u16> {
        self.objects.get(&name.to_ascii_lowercase()).copied()
    }
    fn skill(&self, name: &str) -> Option<u16> {
        self.skills.get(&name.to_ascii_lowercase()).copied()
    }
    fn level_act(&self, level: u16) -> Option<u8> {
        self.acts.get(&level).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed() -> Tables {
        Tables::parse(
            "Id\thcIdx\tNameStr\nskeleton1\t0\tSkeleton\nnihlathakboss\t526\tNihlathak\n",
            "Class\tName\t*ID\nTownPortal\tPortal\t59\nAncientStatue1\tAncientStatue1\t474\nDoorGateLeft\tDoor\t13\nDoorGateRight\tDoor\t14\n",
            "skill\t*Id\ncharstr\nAttack\t0\nBattle Orders\t149\n",
            "Name\tId\tAct\nnull\t0\t0\nRogue Encampment\t1\t0\nArreat Summit\t120\t4\n",
        )
    }

    #[test]
    fn installed_names_resolve_by_their_id_columns() {
        let t = fixed();
        assert_eq!((t.monster("NihlathakBoss"), t.object("townportal"), t.skill("battle orders")), (Some(526), Some(59), Some(149)));
        assert_eq!((t.level_act(120), t.level_act(1), t.level_act(7)), (Some(4), Some(0), None));
        assert_eq!(t.object("AncientStatue1"), Some(474));
        assert_eq!((t.object("DoorGateRight"), t.object("door"), t.object("portal")), (Some(14), Some(13), Some(59)), "Class first, then the first row of a Name");
    }

    #[test]
    fn the_names_file_round_trips() {
        let t = fixed();
        let back = Tables::from_json(&serde_json::to_string(&t.to_json()).unwrap()).unwrap();
        assert_eq!(back, t);
        assert!(!back.is_empty() && Tables::default().is_empty());
        assert!(Tables::from_json(r#"{"stage_names": 2}"#).unwrap_err().contains("stage_names must be 1"));
        assert!(Tables::from_json(r#"{"stage_names": 1, "monsters": {"a": -1}, "objects": {}, "skills": {}, "acts": {}}"#).unwrap_err().contains("monsters.a"));
    }

    #[test]
    fn tables_read_from_a_flat_folder_or_the_game_layout() {
        let base = std::env::temp_dir().join(format!("d2r-stage-tables-{}", std::process::id()));
        let flat = base.join("flat");
        let layout = base.join("game");
        std::fs::create_dir_all(&flat).unwrap();
        std::fs::create_dir_all(layout.join("data/global/excel")).unwrap();
        let texts = ["Id\thcIdx\nzombie1\t7\n", "Class\tName\t*ID\nTownPortal\tPortal\t59\n", "skill\t*Id\nWarcry\t154\n", "Name\tId\tAct\nx\t111\t4\n"];
        for (rel, text) in TABLE_FILES.iter().zip(texts) {
            std::fs::write(flat.join(Path::new(rel).file_name().unwrap()), text).unwrap();
            std::fs::write(layout.join(rel), text).unwrap();
        }
        for dir in [&flat, &layout] {
            let t = Tables::read_dir(dir).unwrap();
            assert_eq!((t.monster("zombie1"), t.object("townportal"), t.skill("warcry"), t.level_act(111)), (Some(7), Some(59), Some(154), Some(4)));
        }
        assert!(Tables::read_dir(&base.join("none")).unwrap_err().contains("monstats.txt"));
        std::fs::remove_dir_all(&base).ok();
    }
}
