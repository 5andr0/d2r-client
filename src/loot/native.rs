//! Native .fltr exchange. The limits below are client resource limits except
//! for the documented 14-character profile name.
use super::Facts;
use serde::{Deserialize, Serialize};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_RULES: usize = 1024;
const MAX_VALUES: usize = 16384;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub rules: Vec<Rule>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", remote = "Self", deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    pub enabled: bool,
    #[serde(rename = "ruleType", with = "rule_type")]
    pub show: bool,
    pub filter_ethereal_socketed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub equipment_rarity: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub equipment_quality: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub equipment_category: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub equipment_item_code: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub item_category: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub item_code: Vec<String>,
    #[serde(
        default,
        deserialize_with = "threshold",
        skip_serializing_if = "Option::is_none"
    )]
    pub gold_filter_value: Option<u32>,
}

// Serde's default struct visitor also accepts positional arrays. Require named
// fields even for alternate profiles nested in settings. Forward the map
// directly to the derived visitor so duplicate keys cannot disappear in a Value.
macro_rules! object_only {
    ($ty:ident) => {
        impl Serialize for $ty {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                $ty::serialize(self, serializer)
            }
        }

        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                struct Object;

                impl<'de> serde::de::Visitor<'de> for Object {
                    type Value = $ty;

                    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        f.write_str(concat!(stringify!($ty), " object"))
                    }

                    fn visit_map<M: serde::de::MapAccess<'de>>(
                        self,
                        map: M,
                    ) -> Result<Self::Value, M::Error> {
                        $ty::deserialize(serde::de::value::MapAccessDeserializer::new(map))
                    }
                }

                d.deserialize_map(Object)
            }
        }
    };
}

object_only!(Profile);
object_only!(Rule);

// An explicit null is malformed. Treating it as absent could broaden a rule.
fn threshold<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    u32::deserialize(d).map(Some)
}

mod rule_type {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(show: &bool, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(if *show { "show" } else { "hide" })
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
        match String::deserialize(d)?.as_str() {
            "show" => Ok(true),
            "hide" => Ok(false),
            _ => Err(serde::de::Error::custom("expected show or hide")),
        }
    }
}

impl Profile {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err("Loot profile exceeds 1 MiB".into());
        }
        let profile: Self =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
                .map_err(|e| format!("Invalid loot profile: {e}"))?;
        profile.validate()?;
        Ok(profile)
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_BYTES {
            return Err("Loot profile exceeds 1 MiB".into());
        }
        Ok(bytes)
    }

    fn validate(&self) -> Result<(), String> {
        if self.name.chars().count() > 14 || self.name.chars().any(char::is_control) {
            return Err("Invalid loot profile name (maximum 14 characters)".into());
        }
        if self.rules.len() > MAX_RULES {
            return Err("Too many loot rules".into());
        }
        let mut remaining = MAX_VALUES;
        for rule in &self.rules {
            remaining = remaining
                .checked_sub(rule.validate()?)
                .ok_or("Too many loot filter values")?;
        }
        Ok(())
    }

    pub fn visible(&self, item: &Facts) -> bool {
        let mut visible = true;
        for rule in self.rules.iter().filter(|r| r.enabled) {
            // Only a definite Hide can suppress a drop. A possible Show protects it.
            match (rule.show, rule.matches(item)) {
                (true, Some(true) | None) => return true,
                (false, Some(true)) => visible = false,
                _ => {}
            }
        }
        visible
    }
}

impl Rule {
    pub fn for_code(name: &str, code: &str, equipment: bool, show: bool) -> Result<Self, String> {
        let mut rule = Self {
            name: name.into(),
            enabled: true,
            show,
            ..Self::default()
        };
        if equipment {
            rule.equipment_item_code.push(code.into());
        } else {
            rule.item_code.push(code.into());
        }
        rule.validate()?;
        Ok(rule)
    }

    fn validate(&self) -> Result<usize, String> {
        if self.name.len() > 256 || self.name.chars().any(char::is_control) {
            return Err("Invalid loot rule name".into());
        }
        let mut count = 0;
        for list in [
            &self.equipment_rarity,
            &self.equipment_quality,
            &self.equipment_category,
            &self.equipment_item_code,
            &self.item_category,
            &self.item_code,
        ] {
            for value in list {
                if value.is_empty()
                    || value.len() > 64
                    || !value.bytes().all(|b| b.is_ascii_graphic())
                {
                    return Err("Invalid loot filter value".into());
                }
                count += 1;
            }
        }
        Ok(count)
    }

    fn matches(&self, item: &Facts) -> Option<bool> {
        let equipment = self.filter_ethereal_socketed
            || !self.equipment_rarity.is_empty()
            || !self.equipment_quality.is_empty()
            || !self.equipment_category.is_empty()
            || !self.equipment_item_code.is_empty();
        let misc = !self.item_category.is_empty() || !self.item_code.is_empty();
        if item.gold.is_some() || item.code == "gld" {
            if let Some(limit) = self.gold_filter_value {
                let gold = item.gold?;
                return Some(if self.show {
                    gold > limit
                } else {
                    gold < limit
                });
            }
        } else if item.code.is_empty()
            && self.gold_filter_value.is_some()
            && item.equipment != Some(true)
        {
            return None;
        }
        if !equipment && !misc {
            return Some(false);
        }
        match item.equipment? {
            true if equipment => {
                let special = if !self.filter_ethereal_socketed {
                    Some(true)
                } else {
                    match (item.ethereal, item.sockets) {
                        (Some(true), _) | (_, Some(1..)) => Some(true),
                        (Some(false), Some(0)) => Some(false),
                        _ => None,
                    }
                };
                all([
                    special,
                    selected(&self.equipment_rarity, item.rarity.as_deref()),
                    selected(&self.equipment_quality, item.tier.as_deref()),
                    base(item, &self.equipment_category, &self.equipment_item_code),
                ])
            }
            false if misc => base(item, &self.item_category, &self.item_code),
            _ => Some(false),
        }
    }
}

fn selected(values: &[String], actual: Option<&str>) -> Option<bool> {
    if values.is_empty() {
        return Some(true);
    }
    let actual = actual.filter(|v| !v.is_empty())?;
    Some(values.iter().any(|v| v == actual))
}

fn base(item: &Facts, categories: &[String], codes: &[String]) -> Option<bool> {
    let code = selected(codes, Some(&item.code));
    if categories.is_empty() {
        return code;
    }
    let category = (!item.categories.is_empty())
        .then(|| categories.iter().any(|v| item.categories.contains(v)));
    // The format guide doesn't specify union vs intersection when both
    // selectors are present. Only decide when both interpretations agree.
    if codes.is_empty() || category == code {
        category
    } else {
        None
    }
}

fn all(conditions: [Option<bool>; 4]) -> Option<bool> {
    if conditions.contains(&Some(false)) {
        Some(false)
    } else if conditions.contains(&None) {
        None
    } else {
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(rules: Vec<Rule>) -> Profile {
        Profile {
            name: "Drops".into(),
            rules,
        }
    }

    #[test]
    fn named_objects_required_for_exchange_and_alternates() {
        for input in [
            r#"["Batch",[]]"#,
            r#"{"name":"Batch","rules":[["A",true,"hide",false,[],[],[],[],[],[],3]]}"#,
            r#"{"name":"Batch","rules":[],"extra":false}"#,
            r#"{"name":"Batch","rules":[],"rules":[]}"#,
            r#"{"name":"Batch","rules":[{"name":"A","enabled":true,"ruleType":"hide","filterEtherealSocketed":false,"extra":false}]}"#,
        ] {
            assert!(Profile::parse(input.as_bytes()).is_err(), "{input}");
            let nested = format!("[{input}]");
            assert!(
                serde_json::from_str::<Vec<Profile>>(&nested).is_err(),
                "{input}"
            );
        }
    }

    #[test]
    fn editing_one_field_preserves_selectors_and_large_gold_threshold() {
        let mut rule = Rule::for_code("A", "hp1", false, false).unwrap();
        rule.item_category = vec!["runes".into(), "unlisted".into()];
        rule.equipment_item_code = vec!["uar".into(), "7cs".into(), "uar".into()];
        rule.gold_filter_value = Some(75_001);
        let original = profile(vec![rule]);
        let mut draft = Profile::parse(&original.encode().unwrap()).unwrap();
        assert_eq!(draft, original);
        draft.rules[0].show = true;
        let bytes = draft.encode().unwrap();
        assert_eq!(Profile::parse(&bytes).unwrap(), draft);
        let alternates = serde_json::to_vec(&[&draft]).unwrap();
        assert_eq!(
            serde_json::from_slice::<Vec<Profile>>(&alternates).unwrap(),
            [draft]
        );
    }

    #[test]
    fn native_exchange() {
        let bytes = br#"{"name":"Drops","rules":[
            {"name":"Bases","enabled":true,"ruleType":"hide","filterEtherealSocketed":true,
             "equipmentQuality":["elite"],"equipmentRarity":["normal","hiQuality"],
             "equipmentCategory":["armo"],"equipmentItemCode":["uar"],
             "itemCategory":["runes"],"itemCode":["r01"],"goldFilterValue":42},
            {"name":"Keep","enabled":false,"ruleType":"show","filterEtherealSocketed":false}
        ]}"#;
        let p = Profile::parse(bytes).unwrap();
        let encoded = p.encode().unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(bytes).unwrap(),
            serde_json::from_slice::<serde_json::Value>(&encoded).unwrap()
        );
        assert_eq!(Profile::parse(&encoded).unwrap(), p);
        assert!(Profile::default().visible(&Facts::default()));
    }

    #[test]
    fn show_wins_in_either_order_and_unknown_show_protects() {
        let mut item = Facts {
            equipment: Some(false),
            code: "r01".into(),
            ..Facts::default()
        };
        let hide = Rule::for_code("Hide", "r01", false, false).unwrap();
        let show = Rule {
            enabled: true,
            show: true,
            item_category: vec!["runes".into()],
            ..Rule::default()
        };
        let mut p = profile(vec![hide, show]);
        assert!(p.visible(&item));
        item.categories = vec!["misc".into(), "runes".into()];
        assert!(p.visible(&item));
        p.rules.reverse();
        assert!(p.visible(&item));
        p.rules[0].enabled = false;
        assert!(!p.visible(&item));
        item.equipment = None;
        assert!(p.visible(&item));
        item.equipment = Some(true);
        assert!(p.visible(&item));
    }

    #[test]
    fn equipment_constraints_and_special_bases() {
        let mut item = Facts {
            equipment: Some(true),
            code: "uar".into(),
            rarity: Some("normal".into()),
            tier: Some("elite".into()),
            categories: vec!["armor".into(), "armo".into()],
            ..Facts::default()
        };
        let mut p = profile(vec![Rule {
            enabled: true,
            equipment_category: vec!["armo".into()],
            equipment_rarity: vec!["normal".into(), "hiQuality".into()],
            equipment_quality: vec!["elite".into()],
            ..Rule::default()
        }]);
        assert!(!p.visible(&item));
        p.rules[0].filter_ethereal_socketed = true;
        assert!(p.visible(&item));
        item.sockets = Some(2);
        assert!(!p.visible(&item));
        item.sockets = Some(0);
        item.ethereal = Some(false);
        assert!(p.visible(&item));
        item.ethereal = Some(true);
        assert!(!p.visible(&item));
        item.tier = None;
        assert!(p.visible(&item));
        item.tier = Some("normal".into());
        assert!(p.visible(&item));
        item.tier = Some("elite".into());
        p.rules[0].equipment_item_code.push("7cs".into());
        assert!(p.visible(&item));
    }

    #[test]
    fn strict_gold_thresholds() {
        let mut p = profile(vec![Rule {
            enabled: true,
            gold_filter_value: Some(100),
            ..Rule::default()
        }]);
        let mut item = Facts {
            code: "gld".into(),
            ..Facts::default()
        };
        assert!(p.visible(&item));
        item.gold = Some(100);
        assert!(p.visible(&item));
        item.gold = Some(99);
        assert!(!p.visible(&item));
        p.rules.push(Rule {
            enabled: true,
            show: true,
            gold_filter_value: Some(99),
            ..Rule::default()
        });
        assert!(!p.visible(&item));
        p.rules[0].gold_filter_value = Some(101);
        item.gold = Some(100);
        assert!(p.visible(&item));
    }

    #[test]
    fn rejects_ambiguous_malformed_or_oversized_input() {
        for extra in [
            r#""enabled":false"#,
            r#""unknown":1"#,
            r#""goldFilterValue":null"#,
            r#""goldFilterValue":-1"#,
            r#""itemCode":[1]"#,
            r#""itemCategory":[""]"#,
        ] {
            let input = format!(
                r#"{{"name":"x","rules":[{{"name":"x","enabled":true,"ruleType":"hide","filterEtherealSocketed":false,{extra}}}]}}"#
            );
            assert!(Profile::parse(input.as_bytes()).is_err(), "{extra}");
        }
        assert!(Profile::parse(&vec![b' '; MAX_BYTES + 1]).is_err());
        assert!(
            profile(vec![Rule::default(); MAX_RULES + 1])
                .encode()
                .is_err()
        );
        assert!(Rule::for_code("Hide", " ", false, false).is_err());
        assert!(Profile::parse(br#"{"name":"123456789012345","rules":[]}"#).is_err());
    }
}
