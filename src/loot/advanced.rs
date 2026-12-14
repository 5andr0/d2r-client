//! Declarative ground-item rules. See docs/loot-filter.md.
use super::Facts;
use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;

const MAX_BYTES: usize = 128 * 1024;
const MAX_RULES: usize = 256;
const MAX_STATS: usize = 32;
const MAX_TEXT: usize = 512;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Script {
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    rules: Vec<Rule>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub show: Option<bool>,
    pub name: Option<String>,
    pub alert: Option<String>,
    pub sound: Option<String>,
    pub glow: bool,
    pub color: Option<String>,
}

/// Inline codes understood by the ground label renderer (item_tooltip::code_tint).
pub fn color_code(name: &str) -> Option<&'static str> {
    [
        ("white", "ÿc0"),
        ("red", "ÿc1"),
        ("green", "ÿc2"),
        ("blue", "ÿc3"),
        ("gold", "ÿc4"),
        ("gray", "ÿc5"),
        ("grey", "ÿc5"),
        ("black", "ÿc6"),
        ("tan", "ÿc7"),
        ("darkgreen", "ÿc:"),
        ("dark green", "ÿc:"),
        ("dark_green", "ÿc:"),
        ("purple", "ÿc;"),
        ("orange", "ÿc8"),
        ("yellow", "ÿc9"),
    ]
    .into_iter()
    .find_map(|(key, code)| key.eq_ignore_ascii_case(name).then_some(code))
}

// Omitted fields are optional. An explicit null must never broaden a hide rule.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Rule {
    when: Conditions,
    #[serde(default, deserialize_with = "present")]
    show: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    alert: Option<String>,
    #[serde(default, deserialize_with = "present")]
    sound: Option<String>,
    #[serde(default, deserialize_with = "present")]
    glow: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    color: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
struct Conditions {
    #[serde(deserialize_with = "present")]
    code: Option<String>,
    #[serde(deserialize_with = "present")]
    category: Option<String>,
    #[serde(deserialize_with = "present")]
    quality: Option<String>,
    #[serde(deserialize_with = "present")]
    tier: Option<String>,
    #[serde(deserialize_with = "present")]
    ethereal: Option<bool>,
    #[serde(deserialize_with = "present")]
    equipment: Option<bool>,
    #[serde(deserialize_with = "present")]
    identified: Option<bool>,
    #[serde(deserialize_with = "present")]
    sockets: Option<Number>,
    #[serde(deserialize_with = "present")]
    gold: Option<Number>,
    #[serde(deserialize_with = "present")]
    level: Option<Number>,
    stats: BTreeMap<u16, Number>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
enum Number {
    Exact(i64),
    Compare(BTreeMap<Operator, i64>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Operator {
    Eq,
    Ne,
    Lt,
    Lte,
    Gt,
    Gte,
}

impl Number {
    fn matches(&self, n: i64) -> bool {
        match self {
            Self::Exact(value) => n == *value,
            Self::Compare(ops) => ops.iter().all(|(&op, &value)| match op {
                Operator::Eq => n == value,
                Operator::Ne => n != value,
                Operator::Lt => n < value,
                Operator::Lte => n <= value,
                Operator::Gt => n > value,
                Operator::Gte => n >= value,
            }),
        }
    }
}

impl Conditions {
    fn matches(&self, f: &Facts) -> bool {
        let text = |want: &Option<String>, actual: Option<&str>| {
            want.as_ref()
                .is_none_or(|s| actual.is_some_and(|v| s.eq_ignore_ascii_case(v)))
        };
        let number = |want: &Option<Number>, actual: Option<u32>| {
            want.as_ref()
                .is_none_or(|test| actual.is_some_and(|v| test.matches(v.into())))
        };
        text(&self.code, Some(&f.code))
            && text(&self.quality, f.rarity.as_deref())
            && text(&self.tier, f.tier.as_deref())
            && self
                .category
                .as_ref()
                .is_none_or(|s| f.categories.iter().any(|c| s.eq_ignore_ascii_case(c)))
            && self.ethereal.is_none_or(|v| f.ethereal == Some(v))
            && self.equipment.is_none_or(|v| f.equipment == Some(v))
            && self.identified.is_none_or(|v| f.identified == Some(v))
            && number(&self.sockets, f.sockets)
            && number(&self.level, f.level)
            && number(&self.gold, f.gold)
            && self
                .stats
                .iter()
                .all(|(id, test)| f.stats.get(id).is_some_and(|&n| test.matches(n)))
    }

    fn validate(&self) -> Result<(), String> {
        if self.stats.len() > MAX_STATS {
            return Err(format!("at most {MAX_STATS} stats per rule"));
        }
        for s in [&self.code, &self.category, &self.quality, &self.tier]
            .into_iter()
            .flatten()
        {
            check_text(s)?;
        }
        for n in [&self.sockets, &self.level, &self.gold]
            .into_iter()
            .flatten()
            .chain(self.stats.values())
        {
            if matches!(n, Number::Compare(ops) if ops.is_empty()) {
                return Err("empty numeric comparison".into());
            }
        }
        Ok(())
    }
}

fn check_text(s: &str) -> Result<(), String> {
    if s.len() > MAX_TEXT || s.trim().is_empty() || s.chars().any(char::is_control) {
        return Err(format!(
            "expected nonblank single-line text up to {MAX_TEXT} bytes"
        ));
    }
    Ok(())
}

impl Script {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err(format!("script exceeds {MAX_BYTES} bytes"));
        }
        let Document { rules } = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let script = Self { rules };
        if script.rules.len() > MAX_RULES {
            return Err(format!("at most {MAX_RULES} rules"));
        }
        for (i, rule) in script.rules.iter().enumerate() {
            rule.validate()
                .map_err(|e| format!("rule {}: {e}", i + 1))?;
        }
        Ok(script)
    }

    pub fn evaluate(&self, item: &Facts) -> Outcome {
        self.evaluate_with_plugin(item, None)
    }

    pub(super) fn evaluate_with_plugin(&self, item: &Facts, plugin: Option<Outcome>) -> Outcome {
        let Some(rule) = self.rules.iter().find(|r| r.when.matches(item)) else {
            return plugin.unwrap_or_default();
        };
        let render = |s: &str, colors| expand(s, Some(item), colors).ok().flatten();
        let mut out = Outcome {
            show: rule.show,
            name: rule.name.as_deref().and_then(|s| render(s, true)),
            alert: rule.alert.as_deref().and_then(|s| render(s, false)),
            sound: rule.sound.clone(),
            glow: rule.glow.unwrap_or(false),
            color: rule.color.clone(),
        };
        // A successful explicit %name wins the name action even when it means
        // "use the formatter". An unavailable substitution still falls through.
        let original = out.name.as_ref().and(rule.name.as_deref()).and_then(json_original);
        // Keep both candidates until combine resolves the tint. Decision adds
        // its UTF-8 bytes to whichever replacement wins, including a fallback.
        let json_name = out.name.take();
        if let Some(plugin) = plugin {
            out = super::combine(out, plugin);
        }
        if let Some(prefix) = original {
            out.name = None;
            if let Some(tint) = prefix {
                out.color = Some(tint.to_owned());
            }
        } else {
            let prefix = out.color.as_deref().and_then(color_code).unwrap_or_default();
            let fits = |name: &String| name.len() + prefix.len() <= MAX_TEXT;
            out.name = json_name.filter(fits).or(out.name.filter(fits));
        }
        out
    }
}

// Recognize template syntax, never a coincidence between expanded and raw text.
// The inner option is the final tint before the single name token.
pub(super) enum LabelPart<'a> {
    Name,
    Tint(&'a str),
    Literal(&'a str),
    Other,
}

pub(super) fn original_label<'a>(parts: impl Iterator<Item = LabelPart<'a>>) -> Option<Option<&'a str>> {
    let mut seen = false;
    let mut tint = None;
    for part in parts {
        match part {
            LabelPart::Name if !seen => seen = true,
            LabelPart::Tint(key) if !seen => tint = Some(key),
            LabelPart::Tint(_) => {}
            // Only a reset after the name is inert. Leave the actual string
            // untouched for alerts and for later rules that append text.
            LabelPart::Literal(text) if seen && only_resets(text) => {}
            _ => return None,
        }
    }
    seen.then_some(tint)
}

fn only_resets(mut text: &str) -> bool {
    while let Some(rest) = text.strip_prefix("|r").or_else(|| text.strip_prefix("|R")) {
        text = rest;
    }
    text.is_empty()
}

fn json_original(template: &str) -> Option<Option<&str>> {
    original_label(template.strip_prefix('%')?.split('%').flat_map(|token| {
        // Keep the pipe suffix in sequence so a reset before the name or
        // followed by visible text cannot be mistaken for a trailing reset.
        let (token, tail) = token.split_at(token.find('|').unwrap_or(token.len()));
        let key = token.strip_prefix("color:").unwrap_or(token);
        let part = if token == "name" {
            LabelPart::Name
        } else if !token.eq_ignore_ascii_case("gold") && color_code(key).is_some() {
            LabelPart::Tint(key)
        } else {
            LabelPart::Other
        };
        std::iter::once(part).chain((!tail.is_empty()).then_some(LabelPart::Literal(tail)))
    }))
}

impl Rule {
    fn validate(&self) -> Result<(), String> {
        self.when.validate()?;
        if self.show.is_none()
            && self.name.is_none()
            && self.alert.is_none()
            && self.sound.is_none()
            && self.glow.is_none()
            && self.color.is_none()
        {
            return Err("expected show, name, alert, sound, glow or color".into());
        }
        // Accept either an installed sounds.txt key or a plain .wav/.flac filename
        // resolved directly inside the loot filter config directory.
        if let Some(key) = &self.sound {
            super::sounds::validate_spec(key)?;
        }
        if self
            .color
            .as_deref()
            .is_some_and(|c| color_code(c).is_none())
        {
            return Err("unknown ground label color".into());
        }
        for (template, colors) in [(&self.name, true), (&self.alert, false)] {
            if let Some(template) = template {
                check_text(template)?;
                expand(template, None, colors)?;
            }
        }
        Ok(())
    }
}

// Ground labels use item_tooltip::chat_runs. A rename made only of formatting
// must not replace the original label or a previous filter's visible name.
pub(super) fn has_label_text(mut text: &str) -> bool {
    loop {
        text = text.trim_start();
        if let Some(after) = text.strip_prefix("\u{ff}c") {
            let Some(code) = after.chars().next() else {
                return false;
            };
            text = &after[code.len_utf8()..];
        } else if text.starts_with("|r") || text.starts_with("|R") {
            text = &text[2..];
        } else if (text.starts_with("|c") || text.starts_with("|C"))
            && text.get(2..10).is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            text = &text[10..];
        } else {
            return !text.is_empty();
        }
    }
}

// With no item, scan the entire template for syntax errors, even after unknown facts.
// Substitutions are appended verbatim and never scanned as new tokens.
fn expand(mut rest: &str, item: Option<&Facts>, colors: bool) -> Result<Option<String>, String> {
    let mut out = String::new();
    while let Some((literal, suffix)) = rest.split_once('%') {
        out.push_str(literal);
        if let Some(after) = suffix.strip_prefix('%') {
            out.push('%');
            rest = after;
            continue;
        }
        let stat = suffix.starts_with("stat:");
        let start = if stat {
            "stat:".len()
        } else if suffix.starts_with("color:") {
            "color:".len()
        } else {
            0
        };
        let len = suffix[start..]
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let (key, after) = suffix.split_at(start + len);
        rest = after;
        // In JSON, bare %gold is always the amount. Keep the shared color
        // vocabulary intact for "color": "gold", BH %GOLD% and PlugY {Gold}.
        let amount = key.eq_ignore_ascii_case("gold");
        if colors
            && !amount
            && let Some(prefix) = color_code(key.strip_prefix("color:").unwrap_or(key))
        {
            out.push_str(prefix);
            continue;
        }
        let boolean = |value: bool| if value { "true" } else { "false" };
        let value = match key {
            "ethereal" => item.and_then(|f| f.ethereal).map(boolean),
            "equipment" => item.and_then(|f| f.equipment).map(boolean),
            "identified" => item.and_then(|f| f.identified).map(boolean),
            "name" => item.map(|f| f.name.as_str()),
            "code" => item.map(|f| f.code.as_str()),
            "quality" => item.and_then(|f| f.rarity.as_deref()),
            "tier" => item.and_then(|f| f.tier.as_deref()),
            _ => {
                let number = match key {
                    "sockets" => item.and_then(|f| f.sockets).map(i64::from),
                    "level" => item.and_then(|f| f.level).map(i64::from),
                    _ if amount => item.and_then(|f| f.gold).map(i64::from),
                    _ if stat => {
                        let id = key[start..]
                            .parse::<u16>()
                            .map_err(|_| format!("invalid stat %{key}"))?;
                        item.and_then(|f| f.stats.get(&id)).copied()
                    }
                    _ => return Err(format!("unknown placeholder %{key}")),
                };
                if let Some(n) = number {
                    out.push_str(&n.to_string());
                } else if item.is_some() {
                    return Ok(None);
                }
                continue;
            }
        };
        if let Some(s) = value.filter(|s| !s.trim().is_empty() && s.len() <= MAX_TEXT) {
            out.push_str(s);
        } else if item.is_some() {
            return Ok(None);
        }
        if out.len() > MAX_TEXT {
            return Ok(None);
        }
    }
    out.push_str(rest);
    Ok((item.is_some() && check_text(&out).is_ok() && (!colors || has_label_text(&out))).then_some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Script {
        let docs = include_str!("../../docs/loot-filter.md");
        let json = docs
            .split_once("```json")
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0;
        Script::parse(json.as_bytes()).unwrap()
    }

    #[test]
    fn documented_rules_use_original_name_and_first_match() {
        let script = example();
        let mut item = Facts {
            name: "Shield".into(),
            code: "abc".into(),
            sockets: Some(4),
            rarity: Some("Normal".into()),
            ethereal: Some(true),
            stats: BTreeMap::from([(39, 20)]),
            ..Default::default()
        };
        assert_eq!(
            script.evaluate(&item),
            Outcome {
                show: Some(true),
                name: Some("Shield [4]".into()),
                alert: Some("Dropped Shield with 4 sockets".into()),
                ..Default::default()
            }
        );
        item.sockets = Some(3);
        assert_eq!(
            script.evaluate(&item),
            Outcome {
                show: None,
                name: Some("Shield (abc) [39 = 20]".into()),
                alert: Some("Ethereal Shield".into()),
                ..Default::default()
            }
        );
        item.stats.insert(39, 19);
        assert_eq!(script.evaluate(&item), Outcome::default());
        item.code = "gld".into();
        assert_eq!(script.evaluate(&item).show, None);
        item.gold = Some(499);
        assert_eq!(script.evaluate(&item).show, Some(false));
        item.gold = Some(500);
        assert_eq!(script.evaluate(&item).show, None);
    }

    #[test]
    fn missing_is_neither_false_nor_zero_nor_unequal() {
        let script = Script::parse(
            br#"{"rules":[
            {"when":{"ethereal":false},"show":false},
            {"when":{"sockets":0},"show":false},
            {"when":{"stats":{"39":{"ne":20}}},"show":false}
        ]}"#,
        )
        .unwrap();
        let mut item = Facts::default();
        assert_eq!(script.evaluate(&item), Outcome::default());
        item.stats.insert(39, -5);
        assert_eq!(script.evaluate(&item).show, Some(false));
        item.stats.clear();
        item.ethereal = Some(false);
        assert_eq!(script.evaluate(&item).show, Some(false));
        assert_eq!(Script::default().evaluate(&item), Outcome::default());
    }

    #[test]
    fn combines_ancestor_category_tier_flags_and_bounds() {
        let script = Script::parse(
            br#"{"rules":[{"when":{
            "category":"armor","equipment":true,"identified":false,"tier":"elite",
            "level":{"gt":19,"lte":40},"stats":{"1":-2,"2":{"eq":0}}
        },"alert":"%tier %level %identified %% %stat:1"}]}"#,
        )
        .unwrap();
        let mut item = Facts {
            categories: vec!["helm".into(), "Armor".into()],
            equipment: Some(true),
            identified: Some(false),
            tier: Some("elite".into()),
            level: Some(40),
            stats: BTreeMap::from([(1, -2), (2, 0)]),
            ..Default::default()
        };
        assert_eq!(
            script.evaluate(&item).alert.as_deref(),
            Some("elite 40 false % -2")
        );
        for level in [19, 41] {
            item.level = Some(level);
            assert_eq!(script.evaluate(&item), Outcome::default());
        }
        item.level = Some(20);
        item.stats.remove(&2);
        assert_eq!(script.evaluate(&item), Outcome::default());
    }

    #[test]
    fn formatted_utf8_label_at_byte_limit_is_never_partially_rendered() {
        let script = Script::parse(
            br#"{"rules":[{"when":{},"show":true,"name":"%red%name%%","alert":"%name%%"}]}"#,
        ).unwrap();
        let red = color_code("red").unwrap();
        let suffix = "🛡";
        let mut item = Facts {
            name: format!("{}{suffix}", "x".repeat(MAX_TEXT - red.len() - suffix.len() - 1)),
            ..Default::default()
        };
        let full = format!("{red}{}%", item.name);
        assert_eq!(full.len(), MAX_TEXT);
        assert_eq!(script.evaluate(&item).name.as_deref(), Some(full.as_str()));

        // Only the escaped percent pushes the colored label over its limit.
        item.name.insert(0, 'x');
        let out = script.evaluate(&item);
        assert_eq!(out.name, None);
        assert_eq!(out.alert, Some(format!("{}%", item.name)));
        assert_eq!(out.show, Some(true));
    }

    #[test]
    fn unavailable_or_oversize_output_only_suppresses_that_action() {
        let script = Script::parse(
            br#"{"rules":[
            {"when":{},"name":"%name!","alert":"%stat:39","show":true},
            {"when":{},"alert":"fallback"}
        ]}"#,
        )
        .unwrap();
        let mut item = Facts {
            name: "%gold".into(),
            ..Default::default()
        };
        assert_eq!(
            script.evaluate(&item),
            Outcome {
                name: Some("%gold!".into()),
                show: Some(true),
                alert: None,
                ..Default::default()
            }
        );
        item.name = "x".repeat(MAX_TEXT);
        assert_eq!(
            script.evaluate(&item),
            Outcome {
                show: Some(true),
                ..Default::default()
            }
        );
    }

    #[test]
    fn gold_amount_is_plain_text_even_in_a_colored_name() {
        let mut item = Facts {
            gold: Some(202),
            ..Default::default()
        };
        let script = Script::parse(
            br#"{"rules":[{"when":{},"name":"Stack %gold","alert":"Found %gold"}]}"#,
        )
        .unwrap();
        let out = script.evaluate(&item);
        assert_eq!(out.name.as_deref(), Some("Stack 202"));
        assert_eq!(out.alert.as_deref(), Some("Found 202"));
        assert_eq!(expand("%gold", Some(&item), true).unwrap().as_deref(), Some("202"));

        let tinted = Script::parse(
            br#"{"rules":[{"when":{},"name":"%blue[Stack] %color:gold%GOLD"}]}"#,
        )
        .unwrap();
        assert_eq!(tinted.evaluate(&item).name.as_deref(), Some("\u{ff}c3[Stack] \u{ff}c4202"));
        item.gold = Some(0);
        assert_eq!(script.evaluate(&item).name.as_deref(), Some("Stack 0"));
        item.gold = None;
        assert_eq!(script.evaluate(&item), Outcome::default());
        assert_eq!(tinted.evaluate(&item).name, None);
    }

    #[test]
    fn original_name_and_tint_keep_formatted_gold_and_base_line() {
        use crate::ground_pick::GroundKey;
        use crate::loot::{Decision, Runtime};

        let key = GroundKey { id: 1, spawn: 2 };
        for (raw, formatted, template, expected) in [
            ("Gold", "202 Gold", "%name", "202 Gold"),
            ("Gold", "202 Gold", "%color:gold%name", "\u{ff}c4202 Gold"),
            ("Gold", "202 Gold", "%blue%color:Red%name%white", "\u{ff}c1202 Gold"),
            ("Spirit", "\u{ff}c5Monarch\nSpirit", "%name", "\u{ff}c5Monarch\nSpirit"),
            ("Spirit", "Monarch\nSpirit", "%blue%name", "\u{ff}c3Monarch\nSpirit"),
            ("Gold", "202 Gold", "Gold", "Gold"),
            ("Gold", "202 Gold", "Pile %name", "Pile Gold"),
            ("Gold", "202 Gold", "%GOLD%name", "202Gold"),
            ("Gold", "202 Gold", "%name%name", "GoldGold"),
            ("Gold", "202 Gold", "%%name", "%name"),
        ] {
            let json = format!(r#"{{"rules":[{{"when":{{}},"name":"{template}","alert":"%name","glow":true}}]}}"#);
            let mut runtime = Runtime::default();
            runtime.settings.advanced_enabled = true;
            runtime.settings.advanced = Script::parse(json.as_bytes()).unwrap();
            let facts = Facts { name: raw.into(), gold: (raw == "Gold").then_some(202), ..Default::default() };
            let decision = Decision::evaluate(&runtime.settings, &facts);
            assert_eq!(decision.alert.as_deref(), Some(raw));
            assert!(decision.glow);
            runtime.decisions.insert(key, decision);
            let mut label = formatted.to_owned();
            runtime.style_label(key, &mut label);
            assert_eq!(label, expected, "{template}");
        }
    }

    #[test]
    fn trailing_resets_keep_the_formatter_and_the_full_plugin_alert() {
        use crate::ground_pick::GroundKey;
        use crate::loot::{Decision, Runtime, store::Plugin};

        let key = GroundKey { id: 1, spawn: 2 };
        let facts = Facts { code: "brs".into(), name: "Stealth".into(), ..Default::default() };
        for (bh, plugy, actions, expected, alert) in [
            ("Loot %NAME%", "Loot {Name}", r#""name":"%red%name|r""#,
                "\u{ff}c1", "\u{ff}c9Loot Stealth"),
            ("%BLUE%%NAME%|R", "{Blue}{Name}|R", r#""name":"%name [%sockets]","color":"green""#,
                "\u{ff}c2", "\u{ff}c9\u{ff}c3Stealth|R"),
            ("%BLUE%%NAME%|r", "{Blue}{Name}|r", r#""sound":"item_gold""#,
                "\u{ff}c3", "\u{ff}c9\u{ff}c3Stealth|r"),
            ("Loot %NAME%", "Loot {Name}", r#""name":"%red%name|R [2]""#,
                "\u{ff}c1Stealth|R [2]", "\u{ff}c9Loot Stealth"),
        ] {
            let json = format!(
                r#"{{"rules":[{{"when":{{"code":"brs"}},{actions}}},{{"when":{{}},"name":"later"}}]}}"#
            );
            for rules in [
                format!("ItemDisplay[brs]: {bh}%CONTINUE%\nItemDisplay[]: %YELLOW%%NAME%%NOTIFY%%GLOW%"),
                format!("Show\n Code brs\n SetName {plugy}\n Continue\nShow\n SetName {{Yellow}}{{Name}}\n ChatNotify True\n Glow True"),
            ] {
                let mut rt = Runtime::default();
                rt.settings.advanced_enabled = true;
                rt.settings.plugin = Some(Plugin::parse(rules.as_bytes()).unwrap());
                rt.settings.advanced = Script::parse(json.as_bytes()).unwrap();
                let decision = Decision::evaluate(&rt.settings, &facts);
                assert_eq!(decision.alert.as_deref(), Some(alert), "{rules}");
                assert!(decision.visible && decision.glow);
                rt.decisions.insert(key, decision);
                // The window probes an empty label to distinguish a complete
                // replacement from a tint to apply independently to each line.
                let mut probe = String::new();
                rt.style_label(key, &mut probe);
                assert_eq!(probe, expected, "{actions} / {rules}");
                let mut label = "\u{ff}c5Breast Plate\nStealth".to_owned();
                rt.style_label(key, &mut label);
                if expected.contains("Stealth") {
                    assert_eq!(label, expected);
                } else {
                    assert_ne!(rt.name(key), Some(probe.as_str()));
                    assert_eq!(label, format!("{expected}\u{ff}c5Breast Plate\nStealth"));
                }
            }
        }
        assert_eq!(json_original("%blue|r%name"), None);
        assert_eq!(json_original("%name|R|r%white"), Some(None));
    }

    #[test]
    fn original_name_retains_starting_color_and_checks_expansion_limits() {
        let facts = Facts { name: "Gold".into(), ..Default::default() };
        for (template, expected) in [("%name", "green"), ("%red%name", "red")] {
            let json = format!(r#"{{"rules":[{{"when":{{}},"color":"green","name":"{template}"}}]}}"#);
            let script = Script::parse(json.as_bytes()).unwrap();
            let out = script.evaluate(&facts);
            assert_eq!(out.name, None);
            assert_eq!(out.color.as_deref(), Some(expected));
            let oversized = Facts { name: "x".repeat(MAX_TEXT + 1), ..Default::default() };
            assert_eq!(script.evaluate(&oversized).color.as_deref(), Some("green"));
        }
    }

    #[test]
    fn formatting_only_names_leave_the_label_available_for_tinting() {
        let script = Script::parse(
            br#"{"rules":[{"when":{},"name":"%red %color:blue |c00FF0000|r","color":"green","glow":true}]}"#,
        )
        .unwrap();
        let out = script.evaluate(&Facts::default());
        assert_eq!(out.name, None);
        assert_eq!(out.color.as_deref(), Some("green"));
        assert!(out.glow);
        assert!(has_label_text("\u{ff}c1|c00FF0000|R\u{00e9}"));
        assert!(has_label_text("|c123"));
        assert!(!has_label_text("\u{ff}c1 \u{ff}c3"));
    }

    #[test]
    fn label_colors_glow_and_installed_sound_key() {
        let script = Script::parse(
            br#"{"rules":[{"when":{},"color":"gold",
            "name":"%red%name %blue[%sockets]%white!", "sound":"item_gold", "glow":true}]}"#,
        )
        .unwrap();
        let item = Facts {
            name: "Shield".into(),
            sockets: Some(4),
            ..Default::default()
        };
        assert_eq!(
            script.evaluate(&item),
            Outcome {
                name: Some("ÿc1Shield ÿc3[4]ÿc0!".into()),
                color: Some("gold".into()),
                sound: Some("item_gold".into()),
                glow: true,
                ..Default::default()
            }
        );
        assert_eq!(color_code("GOLD"), Some("ÿc4"));
        assert_eq!(color_code("grey"), Some("ÿc5"));
        assert_eq!(color_code("green"), Some("ÿc2"));
        assert_eq!(color_code("darkgreen"), Some("ÿc:"));
        assert_eq!(color_code("dark green"), Some("ÿc:"));
        assert_eq!(color_code("DARK_GREEN"), Some("ÿc:"));
        assert_eq!(color_code("dark_green"), Some("ÿc:"));
        assert_eq!(color_code("unknown"), None);
        for action in [
            r#""glow":true"#,
            r#""color":"orange""#,
            r#""color":"dark_green""#,
            r#""name":"%dark_green%name""#,
            r#""name":"%color:dark_green%name""#,
            r#""sound":"item_gold""#,
            r#""sound":"ding.wav""#,
            r#""sound":"high-rune_1.flac""#,
        ] {
            let json = format!(r#"{{"rules":[{{"when":{{}},{action}}}]}}"#);
            assert_ne!(
                Script::parse(json.as_bytes()).unwrap().evaluate(&item),
                Outcome::default()
            );
        }
    }

    #[test]
    fn malformed_or_oversize_scripts_are_rejected() {
        for rule in [
            r#"{"when":{},"sound":"../item_gold"}"#,
            r#"{"when":{},"sound":"../ding.wav"}"#,
            r#"{"when":{},"sound":"sub/ding.wav"}"#,
            r#"{"when":{},"sound":"C:\\alert.wav"}"#,
            r#"{"when":{},"sound":".hidden.wav"}"#,
            r#"{"when":{},"sound":"foo..bar.wav"}"#,
            r#"{"when":{},"sound":"CON.wav"}"#,
            r#"{"when":{},"sound":"ding.mp3"}"#,
            r#"{"when":{},"sound":"%name"}"#,
            r#"{"when":{},"sound":""}"#,
            r#"{"when":{},"glow":1}"#,
            r##"{"when":{},"color":"#ff0044"}"##,
            r#"{"when":{},"alert":"%red%name"}"#,
            r#"{"when":{},"alert":"%color:gold%gold"}"#,
            r#"{"when":{},"name":"%color:unknown%name"}"#,
            r#"{"show":false}"#,
            r#"{"when":{}}"#,
            r#"{"when":{"ethereal":null},"show":false}"#,
            r#"{"when":{"socket":4},"show":false}"#,
            r#"{"when":{"level":{}},"show":false}"#,
            r#"{"when":{"level":{"over":1}},"show":false}"#,
            r#"{"when":{"stats":{"65536":1}},"show":false}"#,
            r#"{"when":{},"name":"%name %unknown"}"#,
            r#"{"when":{},"name":"%stat:65536"}"#,
            r#"{"when":{},"alert":"line\nbreak"}"#,
            r#"{"when":{},"run":"command","show":true}"#,
        ] {
            let json = format!(r#"{{"rules":[{rule}]}}"#);
            assert!(Script::parse(json.as_bytes()).is_err(), "{rule}");
        }
        let rules = vec![r#"{"when":{},"show":true}"#; MAX_RULES + 1].join(",");
        assert!(Script::parse(format!(r#"{{"rules":[{rules}]}}"#).as_bytes()).is_err());
        let mut bytes = br#"{"rules":[]}"#.to_vec();
        bytes.resize(MAX_BYTES + 1, b' ');
        assert!(Script::parse(&bytes).is_err());
    }
}
