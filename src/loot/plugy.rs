//! Bounded subset of https://github.com/dschu012/d2lootfilter#basic-syntax
//! and its doc/ENG/Stats.md and rune-name reference. No plugin or profile is loaded.
//! Missing facts are distinct from zero, including inside negative comparisons.
//!
//! Weight subset (README Actions and Conditions):
//! - `Weight source` or `Weight source * integer` in a rule or style. A source
//!   is a supported quoted stat, `Stat(id[, 0])`, or a flat Min/MinIn/Max of
//!   up to 16 such stats. No inline sums, grouping or chained products.
//! - Matching actions add to a per-item total starting at zero. Use Continue
//!   to reach a later rule with `HasWeight [=|!=|<|<=|>|>=] integer` (default
//!   equality). Conditions read the total before their own block's actions.
//! - Signed decimal i64 operands and checked products/sums. Missing inputs,
//!   uncertain contributions and overflow make the total unknown thereafter.
//!   At most 1024 contributions per filter, counting every style expansion.
use super::{Facts, advanced::Outcome};
use std::collections::BTreeMap;

const MAX_TEXT: usize = 512;
const RUNES: &str = "El Eld Tir Nef Eth Ith Tal Ral Ort Thul Amn Sol Shael Dol Hel Io Lum Ko Fal Lem Pul Um Mal Ist Gul Vex Ohm Lo Sur Ber Jah Cham Zod";
const RARITY: &[&str] = &[
    "inferior", "normal", "superior", "magic", "set", "rare", "unique", "crafted",
];
const QUALITY: &[&str] = &["normal", "exceptional", "elite"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    rules: Vec<Rule>,
    styles: BTreeMap<String, Vec<Action>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Rule {
    show: bool,
    more: bool,
    conditions: Vec<Condition>,
    actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    Name(Vec<Part>),
    Notify(bool),
    Sound(String),
    Glow(bool),
    Style(String),
    Weight(StatValue, i64),
    Unrendered,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Literal(String),
    Tint { key: String, code: &'static str },
    Name,
    Sockets,
    Rune,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Condition {
    Text(String, bool, Vec<String>),
    Flag(String, bool),
    Numeric(Field, Test),
    HasWeight(Test),
    // OR of AND groups, with no recursive evaluation.
    Stats(Vec<Vec<StatTerm>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Sockets,
    Level,
    Gold,
    Rune,
    Rarity,
    Quality,
    Stat(u16),
    // Flat stat 31 is not total defense.
    Defense,
    Width,
    Height,
    CharacterLevel,
    Price,
    Difficulty,
    AllResist,
    AnyResist,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Test {
    List(Vec<i64>, bool),
    Range(i64, i64),
    Compare(&'static str, i64),
}

fn boolean(s: &str) -> Result<bool, String> {
    match s.to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err("expected True or False".into()),
    }
}

fn rune(code: &str) -> Option<i64> {
    let n = code.strip_prefix('r')?;
    (n.len() == 2 && n.bytes().all(|b| b.is_ascii_digit()))
        .then(|| n.parse().ok())
        .flatten()
        .filter(|v| (1..=33).contains(v))
}

fn rank(values: &[&str], s: &str) -> Option<i64> {
    values
        .iter()
        .position(|v| v.eq_ignore_ascii_case(s))
        .map(|n| n as i64)
}

impl Field {
    fn value(self, item: &Facts) -> Option<i64> {
        Some(match self {
            Self::Sockets | Self::Stat(194) => item.sockets?.into(),
            Self::Level => item.level?.into(),
            Self::Defense if item.identified == Some(true) && item.armor == Some(true) => item.defense?,
            Self::Defense | Self::Price => return None,
            Self::Width => item.size?[0].into(),
            Self::Height => item.size?[1].into(),
            Self::CharacterLevel => item.character_level?.into(),
            Self::Difficulty => item.difficulty.filter(|&d| d <= 2)? as i64,
            Self::Gold => item.gold?.into(),
            Self::Rune => rune(&item.code)?,
            Self::Rarity => match item.rarity.as_deref()? {
                "lowQuality" => 0,
                "hiQuality" => 2,
                name => rank(RARITY, name)?,
            },
            Self::Quality => rank(QUALITY, item.tier.as_deref()?)?,
            Self::Stat(id) => *item.stats.get(&id)?,
            Self::AllResist | Self::AnyResist => {
                let v = [
                    *item.stats.get(&39)?,
                    *item.stats.get(&41)?,
                    *item.stats.get(&43)?,
                    *item.stats.get(&45)?,
                ];
                if self == Self::AllResist {
                    v.into_iter().min()?
                } else {
                    v.into_iter().filter(|n| *n != 0).max()?
                }
            }
        })
    }

    fn operand(self, s: &str) -> Result<i64, String> {
        let s = s.trim();
        match self {
            Self::Rarity => rank(RARITY, s),
            Self::Quality => rank(QUALITY, s),
            Self::Difficulty => rank(&["normal", "nightmare", "hell"], s),
            Self::Rune => {
                let lower = s.to_ascii_lowercase();
                let name = lower.strip_suffix(" rune").unwrap_or(&lower);
                RUNES
                    .split_whitespace()
                    .position(|r| r.eq_ignore_ascii_case(name))
                    .map(|i| i as i64 + 1)
                    .or_else(|| s.parse().ok().filter(|n| (1..=33).contains(n)))
            }
            Self::Stat(_) | Self::AllResist | Self::AnyResist => s.parse().ok(),
            _ => s.parse::<u32>().ok().map(i64::from),
        }
        .ok_or_else(|| format!("invalid {self:?} operand '{s}'"))
    }
}

fn operator(s: &str) -> (&'static str, &str) {
    for op in ["!=", "<=", ">=", "<", ">", "="] {
        if let Some(rhs) = s.strip_prefix(op) {
            return (op, rhs.trim());
        }
    }
    ("=", s)
}

impl Test {
    fn parse(field: Field, s: &str) -> Result<Self, String> {
        if let Some(range) = s
            .strip_prefix("in")
            .filter(|r| r.starts_with(char::is_whitespace))
        {
            let range = range.trim();
            let split = range
                .char_indices()
                .skip(1)
                .find(|(_, c)| *c == '-')
                .ok_or("expected in X-Y")?
                .0;
            let lo = field.operand(&range[..split])?;
            let hi = field.operand(&range[split + 1..])?;
            if lo > hi {
                return Err("reversed range".into());
            }
            return Ok(Self::Range(lo, hi));
        }
        let (op, rhs) = operator(s);
        if matches!(op, "=" | "!=") {
            let values = rhs
                .split(',')
                .map(|v| field.operand(v))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Self::List(values, op == "!="))
        } else {
            Ok(Self::Compare(op, field.operand(rhs)?))
        }
    }

    fn matches(&self, n: i64) -> bool {
        match self {
            Self::List(values, neg) => values.contains(&n) != *neg,
            Self::Range(lo, hi) => *lo <= n && n <= *hi,
            Self::Compare(op, v) => match *op {
                ">" => n > *v,
                ">=" => n >= *v,
                "<" => n < *v,
                "<=" => n <= *v,
                _ => false,
            },
        }
    }
}

fn stat_source(s: &str) -> Result<(Field, &str), String> {
    let s = s.trim();
    let (field, rhs) = if let Some(quoted) = s.strip_prefix('"') {
        let (key, rhs) = quoted.split_once('"').ok_or("unterminated stat name")?;
        let field = match key.to_ascii_lowercase().as_str() {
            "all resist" | "all resists" => Field::AllResist,
            "any resist" => Field::AnyResist,
            key => Field::Stat(match key {
                "strength" => 0,
                "energy" => 1,
                "dexterity" => 2,
                "vitality" => 3,
                "life" => 7,
                "mana" => 9,
                "enhanced defense" => 16,
                "enhanced damage" => 17,
                "attack rating" => 19,
                "minimum damage" => 21,
                "maximum damage" => 22,
                "defense" => 31,
                "fire resist" => 39,
                "lightning resist" => 41,
                "cold resist" => 43,
                "poison resist" => 45,
                "durability" => 75,
                "gold find" => 79,
                "magic find" => 80,
                "required level" => 92,
                "increased attack speed" => 93,
                "faster run walk" => 96,
                "faster hit recovery" => 99,
                "faster cast rate" => 105,
                "mana after each kill" => 138,
                "repairs durability" => 252,
                _ => return Err(format!("unsupported stat '{key}'")),
            }),
        };
        (field, rhs)
    } else {
        let (args, rhs) = s
            .strip_prefix("stat(")
            .and_then(|v| v.split_once(')'))
            .ok_or("expected quoted stat or Stat(id)")?;
        let mut args = args.split(',').map(str::trim);
        let id = args
            .next()
            .unwrap_or_default()
            .parse::<u16>()
            .map_err(|_| "invalid stat ID")?;
        if !matches!(args.next(), None | Some("0")) || args.next().is_some() {
            return Err("layered stats are unsupported".into());
        }
        (Field::Stat(id), rhs)
    };
    Ok((field, rhs.trim()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StatTerm {
    value: StatValue,
    test: Test,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StatValue {
    op: &'static str,
    fields: Vec<Field>,
}

fn stat_term(s: &str) -> Result<StatTerm, String> {
    let (value, rhs) = StatValue::parse(s)?;
    let test = Test::parse(value.fields[0], rhs)?;
    Ok(StatTerm { value, test })
}

impl StatTerm {
    fn matches(&self, item: &Facts) -> Option<bool> {
        Some(self.test.matches(self.value.evaluate(item)?))
    }
}

impl StatValue {
    fn parse(s: &str) -> Result<(Self, &str), String> {
        let s = s.trim();
        for op in ["minin(", "min(", "max("] {
            if let Some(mut rest) = s.strip_prefix(op) {
                let mut fields = Vec::new();
                loop {
                    let (field, tail) = stat_source(rest)?;
                    fields.push(field);
                    if let Some(rhs) = tail.strip_prefix(')') {
                        return Ok((Self { op, fields }, rhs.trim()));
                    }
                    rest = tail
                        .strip_prefix(',')
                        .ok_or("expected comma or closing parenthesis")?;
                }
            }
        }
        let (field, rhs) = stat_source(s)?;
        Ok((
            Self {
                op: "",
                fields: vec![field],
            },
            rhs,
        ))
    }

    fn evaluate(&self, item: &Facts) -> Option<i64> {
        let mut result: Option<i64> = None;
        for field in &self.fields {
            let n = field.value(item)?;
            if n == 0 && matches!(self.op, "min(" | "max(") {
                continue;
            }
            result = Some(match result {
                None => n,
                Some(prev) if self.op == "max(" => prev.max(n),
                Some(prev) => prev.min(n),
            });
        }
        result
    }
}

fn weight_action(s: &str) -> Result<Action, String> {
    let normalized = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let (value, rest) = StatValue::parse(&normalized).map_err(|e| format!("Weight: {e}"))?;
    if value.fields.len() > 16 {
        return Err("Weight exceeds 16 stat inputs".into());
    }
    let factor = if rest.is_empty() {
        1
    } else {
        rest.strip_prefix('*')
            .and_then(|n| n.trim().parse::<i64>().ok())
            .ok_or("Weight expects a stat optionally multiplied by one signed integer")?
    };
    Ok(Action::Weight(value, factor))
}

// Short circuit only on a decisive value. An unknown exception must not
// fall through to a broad Hide later in the file.
fn combine(values: impl Iterator<Item = Option<bool>>, all: bool) -> Option<bool> {
    let mut result = Some(all);
    for value in values {
        if value == Some(!all) {
            return value;
        }
        if value.is_none() {
            result = None;
        }
    }
    result
}

impl Condition {
    fn parse(key: &str, s: &str) -> Result<Self, String> {
        let field = match key {
            "type" | "class" | "code" => {
                let (op, rhs) = operator(s);
                if !matches!(op, "=" | "!=") || rhs.starts_with("in ") {
                    return Err("expected text equality".into());
                }
                let mut values = Vec::new();
                for v in rhs.split(',').map(str::trim) {
                    if v.is_empty()
                        || v.contains(['<', '>', '=', '!', '"'])
                        || (key == "code"
                            && (v.len() != 3 || !v.bytes().all(|b| b.is_ascii_alphanumeric())))
                    {
                        return Err(format!("invalid {key} value '{v}'"));
                    }
                    values.push(v.to_owned());
                }
                return Ok(Self::Text(key.into(), op == "!=", values));
            }
            "ethereal" | "identified" | "armor" | "weapon" | "runeword" => {
                return Ok(Self::Flag(key.into(), boolean(s)?));
            }
            "hasweight" => {
                let (op, rhs) = operator(s);
                let n = rhs
                    .parse::<i64>()
                    .map_err(|_| "HasWeight expects a comparison with one signed integer")?;
                return Ok(Self::HasWeight(match op {
                    "=" | "!=" => Test::List(vec![n], op == "!="),
                    _ => Test::Compare(op, n),
                }));
            }
            "stats" => {
                let normalized = s
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_ascii_lowercase();
                let groups = normalized
                    .split(" or ")
                    .map(|group| {
                        group
                            .split(" and ")
                            .map(stat_term)
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                return Ok(Self::Stats(groups));
            }
            "sockets" => Field::Sockets,
            "itemlevel" => Field::Level,
            "gold" => Field::Gold,
            "defense" => Field::Defense,
            "width" => Field::Width,
            "height" => Field::Height,
            "characterlevel" => Field::CharacterLevel,
            "price" => Field::Price,
            "difficulty" => Field::Difficulty,
            "rune" => Field::Rune,
            "rarity" => Field::Rarity,
            "quality" => Field::Quality,
            _ => return Err(format!("unsupported directive '{key}'")),
        };
        Ok(Self::Numeric(field, Test::parse(field, s)?))
    }

    fn matches(&self, f: &Facts, weight: Option<i64>) -> Option<bool> {
        match self {
            Self::HasWeight(test) => Some(test.matches(weight?)),
            Self::Text(key, neg, values) => {
                let any = |s: &str| values.iter().any(|v| s.eq_ignore_ascii_case(v));
                let hit = match key.as_str() {
                    "code" if !f.code.is_empty() => any(&f.code),
                    "type" => any(f.base_name.as_deref().filter(|s| !s.is_empty())?),
                    "class" if !f.types.is_empty() => f.types.iter().any(|v| any(v)),
                    _ => return None,
                };
                Some(hit != *neg)
            }
            Self::Flag(key, want) => {
                let value = match key.as_str() {
                    "ethereal" => f.ethereal,
                    "identified" => f.identified,
                    "armor" => f.armor,
                    "weapon" => f.weapon,
                    "runeword" => f.runeword,
                    _ => None,
                };
                Some(value? == *want)
            }
            Self::Numeric(Field::Rune, _) if !f.code.is_empty() && rune(&f.code).is_none() => {
                Some(false)
            }
            Self::Numeric(field, test) => Some(test.matches(field.value(f)?)),
            Self::Stats(groups) => combine(
                groups
                    .iter()
                    .map(|terms| combine(terms.iter().map(|term| term.matches(f)), true)),
                false,
            ),
        }
    }
}

fn template(mut s: &str) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    let mut content = false;
    while !s.is_empty() {
        if let Some(after) = s.strip_prefix('{') {
            let (token, tail) = after.split_once('}').ok_or("unclosed SetName token")?;
            let part = match token.to_ascii_lowercase().as_str() {
                "name" => Part::Name,
                "sockets" => Part::Sockets,
                "rune number" => Part::Rune,
                _ => {
                    let code = super::advanced::color_code(token)
                        .ok_or_else(|| format!("unsupported SetName token '{{{token}}}'"))?;
                    s = tail;
                    parts.push(Part::Tint { key: token.to_ascii_lowercase(), code });
                    continue;
                }
            };
            parts.push(part);
            content = true;
            s = tail;
        } else {
            let (literal, tail) = s.split_at(s.find('{').unwrap_or(s.len()));
            if literal.contains('}')
                || literal.contains('\u{ff}')
                || literal.chars().any(char::is_control)
            {
                return Err("invalid SetName literal".into());
            }
            content |= !literal.trim().is_empty();
            parts.push(Part::Literal(literal.into()));
            s = tail;
        }
    }
    if !content {
        return Err("SetName needs visible text".into());
    }
    Ok(parts)
}

fn render(parts: &[Part], item: &Facts, previous: &str) -> Option<String> {
    let mut out = String::new();
    for part in parts {
        let number;
        let text = match part {
            Part::Name => previous,
            Part::Tint { code, .. } => *code,
            Part::Literal(s) => s.as_str(),
            Part::Sockets => {
                number = item.sockets?.to_string();
                &number
            }
            Part::Rune => {
                number = rune(&item.code)?.to_string();
                &number
            }
        };
        if text.is_empty() || text.len() > MAX_TEXT - out.len() {
            return None;
        }
        out.push_str(text);
    }
    super::advanced::has_label_text(&out).then_some(out)
}

// Report the first physical line and total per directive, even in unused
// styles. Keep warnings bounded and emit only after the entire file parses.
#[derive(Default)]
struct Diagnostics(BTreeMap<String, (usize, usize, &'static str)>);

impl Diagnostics {
    fn record(&mut self, key: &str, line: usize, reason: &'static str) {
        self.0.entry(key.to_owned()).or_insert((line, 0, reason)).1 += 1;
    }
}

impl Filter {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let (filter, diagnostics) = Self::parse_with_diagnostics(bytes)?;
        for (key, (line, count, reason)) in diagnostics.0 {
            eprintln!("item.filter line {line}: {key} ({count} total): {reason}");
        }
        Ok(filter)
    }

    fn parse_with_diagnostics(bytes: &[u8]) -> Result<(Self, Diagnostics), String> {
        let mut diagnostics = Diagnostics::default();
        if bytes.len() > 256 * 1024 {
            return Err("item.filter exceeds 256 KiB".into());
        }
        let text =
            std::str::from_utf8(bytes).map_err(|e| format!("item.filter requires UTF-8: {e}"))?;
        let mut filter = Self::default();
        let mut style = None;
        let mut lines = 0;
        let mut contributions = 0;
        for (index, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = raw.split_once('#').map_or(raw, |(prefix, _)| prefix).trim();
            if line.is_empty() {
                continue;
            }
            lines += 1;
            contributions += filter
                .line(line, &mut style, lines, index + 1, &mut diagnostics)
                .map_err(|e| format!("item.filter line {}: {e}", index + 1))?;
            if contributions > 1024 {
                return Err(format!(
                    "item.filter line {}: more than 1024 expanded Weight actions",
                    index + 1
                ));
            }
        }
        Ok((filter, diagnostics))
    }

    // Returns the number of Weight actions added to executable rules.
    fn line(
        &mut self,
        line: &str,
        style: &mut Option<String>,
        lines: usize,
        physical: usize,
        diagnostics: &mut Diagnostics,
    ) -> Result<usize, String> {
        if lines > 8192 || line.len() > 2048 {
            return Err("too many directives or line too long".into());
        }
        if line.chars().any(|c| c.is_control() && c != '\t') {
            return Err("invalid control character".into());
        }
        let (key, s) = line
            .split_once(char::is_whitespace)
            .map_or((line, ""), |(k, v)| (k, v.trim()));
        let key = key.to_ascii_lowercase();
        let key = key.as_str();
        if matches!(key, "show" | "hide" | "style") {
            if self.rules.len() + self.styles.len() >= 1024 {
                return Err("too many blocks".into());
            }
            if key == "style" {
                if s.is_empty() || s.len() > 128 || self.styles.contains_key(s) {
                    return Err("invalid or duplicate Style".into());
                }
                self.styles.insert(s.into(), Vec::new());
                *style = Some(s.into());
            } else {
                if !s.is_empty() {
                    return Err("expected Show or Hide alone".into());
                }
                *style = None;
                self.rules.push(Rule {
                    show: key == "show",
                    ..Rule::default()
                });
            }
            return Ok(0);
        }
        if style.is_none() && self.rules.last().is_some_and(|r| r.more) {
            return Err("Continue must end a block".into());
        }
        if key == "continue" && style.is_none() && s.is_empty() {
            self.rules.last_mut().ok_or("Continue outside a rule")?.more = true;
            return Ok(0);
        }
        if s.is_empty() {
            return Err(format!("missing argument or unsupported directive '{key}'"));
        }
        let action = match key {
            "setname" if s.len() <= MAX_TEXT => Action::Name(template(s)?),
            "setname" => return Err("SetName exceeds 512 bytes".into()),
            "weight" => weight_action(s)?,
            "chatnotify" => Action::Notify(boolean(s)?),
            "setbackgroundcolor" | "setinventorycolor" | "setbordercolor" | "minimapicon" => {
                let index = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    Some(hex) => u8::from_str_radix(hex, 16),
                    None => s.parse::<u8>(),
                };
                if super::advanced::color_code(s).is_none() && index.is_err() {
                    return Err(format!(
                        "invalid {key}: expected color name or palette index 0..255"
                    ));
                }
                diagnostics.record(key, physical, "visual action skipped; no renderer support");
                Action::Unrendered
            }
            "setdescription" => {
                // Opaque description text never enters the ground name renderer.
                diagnostics.record(key, physical, "description skipped; no tooltip output");
                Action::Unrendered
            }
            "sound" => {
                super::sounds::validate_spec(s)?;
                Action::Sound(s.into())
            }
            "glow" => Action::Glow(boolean(s)?),
            "setstyle" => {
                if style.is_some() || !self.styles.contains_key(s) {
                    return Err("SetStyle must reference a preceding style from a rule".into());
                }
                Action::Style(s.into())
            }
            _ if style.is_some() => return Err(format!("unsupported style action '{key}'")),
            _ => {
                let rule = self
                    .rules
                    .last_mut()
                    .ok_or("expected Show, Hide or Style")?;
                if rule.conditions.len() >= 64 {
                    return Err("too many conditions".into());
                }
                let condition = Condition::parse(key, s)?;
                if matches!(condition, Condition::Numeric(Field::Price, _)) {
                    diagnostics.record(
                        key,
                        physical,
                        "input unavailable; condition unknown, possible Show blocks hiding",
                    );
                }
                rule.conditions.push(condition);
                return Ok(0);
            }
        };
        // Styles can only reference actions directly, so expansion is flat.
        let contributions = if style.is_some() {
            0
        } else {
            self.expand(&action)
                .iter()
                .filter(|a| matches!(a, Action::Weight(..)))
                .count()
        };
        let actions = if let Some(name) = style {
            self.styles.get_mut(name).ok_or("unknown style")?
        } else {
            &mut self
                .rules
                .last_mut()
                .ok_or("action outside a rule")?
                .actions
        };
        if actions.len() >= 16 {
            return Err("too many actions".into());
        }
        actions.push(action);
        Ok(contributions)
    }

    fn expand<'a>(&'a self, action: &'a Action) -> &'a [Action] {
        match action {
            Action::Style(key) => self.styles[key].as_slice(),
            other => std::slice::from_ref(other),
        }
    }

    pub fn evaluate(&self, item: &Facts) -> Option<Outcome> {
        self.evaluate_inner(item, false)
    }

    // When layering over a native profile, distinguish a possible Show
    // from a genuine miss. Explicit JSON visibility still takes priority.
    pub(super) fn evaluate_for_runtime(&self, item: &Facts) -> Option<Outcome> {
        self.evaluate_inner(item, true)
    }

    fn evaluate_inner(&self, item: &Facts, runtime: bool) -> Option<Outcome> {
        let mut out = Outcome::default();
        let mut notify = false;
        let mut original = true;
        let mut tint = None;
        // A possible Show that would stop processing protects the drop. A
        // possible continued Show only does until a later confirmed block
        // decides visibility, which wins in both branches.
        let mut uncertain_show = false;
        let mut continued_show = false;
        let mut unresolved_hide_name = false;
        let mut weight = Some(0_i64);
        for rule in &self.rules {
            let mut actions = rule.actions.iter().flat_map(|action| self.expand(action));
            match combine(
                rule.conditions.iter().map(|c| c.matches(item, weight)),
                true,
            ) {
                Some(true) => {}
                Some(false) => continue,
                None => {
                    if rule.more {
                        continued_show |= rule.show;
                    } else {
                        uncertain_show |= rule.show;
                    }
                    if actions.any(|a| matches!(a, Action::Weight(..))) {
                        weight = None;
                    }
                    continue;
                }
            }
            out.show = Some(rule.show);
            continued_show = false;
            for action in actions {
                match action {
                    Action::Weight(value, factor) => {
                        weight = weight.and_then(|total| {
                            total.checked_add(value.evaluate(item)?.checked_mul(*factor)?)
                        });
                    }
                    Action::Name(parts) => {
                        let previous = out.name.as_deref().unwrap_or(&item.name);
                        if let Some(name) = render(parts, item, previous) {
                            if runtime && original {
                                use super::advanced::{LabelPart, original_label};
                                match original_label(parts.iter().map(|part| match part {
                                    Part::Name => LabelPart::Name,
                                    Part::Literal(text) => LabelPart::Literal(text),
                                    Part::Tint { key, .. } => LabelPart::Tint(key),
                                    _ => LabelPart::Other,
                                })) {
                                    // Wrapping a previous tint puts it closest to the name.
                                    Some(Some(key)) => { tint.get_or_insert_with(|| key.to_owned()); }
                                    Some(None) => {}
                                    None => original = false,
                                }
                            }
                            out.name = Some(name);
                        } else if !rule.show {
                            unresolved_hide_name = true;
                        }
                    }
                    Action::Notify(on) => notify = *on,
                    Action::Unrendered => {}
                    Action::Sound(key) => out.sound = Some(key.clone()),
                    Action::Glow(on) => out.glow = *on,
                    Action::Style(_) => unreachable!("nested styles are rejected"),
                }
            }
            if !rule.more {
                break;
            }
        }
        let uncertain_show = uncertain_show || continued_show;
        if runtime && uncertain_show && out.show != Some(true) {
            // Do not synthesize labels, alerts or sounds for an uncertain rule.
            return Some(Outcome {
                show: Some(true),
                ..Outcome::default()
            });
        }
        if !out.show? && (uncertain_show || unresolved_hide_name || item.code.is_empty()) {
            return None;
        }
        if notify {
            let label = out.name.as_ref().unwrap_or(&item.name);
            if !label.is_empty() && label.len() <= MAX_TEXT {
                out.alert = Some(label.clone());
            }
        }
        // The renderer adds gold amounts and runeword bases after Facts is built.
        // Keep the expanded string through Continue and ChatNotify only.
        if runtime && original {
            out.name = None;
            out.color = tint;
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(script: &str, f: &Facts) -> Option<Outcome> {
        Filter::parse(script.as_bytes()).unwrap().evaluate(f)
    }

    #[test]
    fn name_and_tint_keep_formatted_gold_and_runeword_labels() {
        use crate::ground_pick::GroundKey;
        use crate::loot::{Decision, Runtime, store::Plugin};

        let key = GroundKey { id: 8, spawn: 1 };
        for (code, raw, formatted) in [
            ("gld", "Gold", "202 Gold"),
            ("uit", "Spirit", "\u{ff}c5Monarch\nSpirit"),
        ] {
            let facts = Facts {
                code: code.into(),
                name: raw.into(),
                gold: (code == "gld").then_some(202),
                runeword: Some(code == "uit"),
                ..Facts::default()
            };
            for (action, prefix) in [("{Name}", ""), ("{Blue}{Name}", "\u{ff}c3")] {
                let text = format!("Show\n SetName {action}\n ChatNotify True");
                let mut rt = Runtime::default();
                rt.settings.advanced_enabled = true;
                rt.settings.plugin = Some(Plugin::parse(text.as_bytes()).unwrap());
                let decision = Decision::evaluate(&rt.settings, &facts);
                assert_eq!(decision.alert, Some(format!("{prefix}{raw}")));
                rt.decisions.insert(key, decision);
                let mut label = formatted.to_owned();
                rt.style_label(key, &mut label);
                assert_eq!(label, format!("{prefix}{formatted}"));

                // The window probes with an empty label before tinting individual rows.
                let mut probe = String::new();
                rt.style_label(key, &mut probe);
                assert_eq!(probe, prefix);
                assert_ne!(rt.name(key), Some(probe.as_str()));
            }
        }
    }

    #[test]
    fn only_successful_pass_throughs_keep_the_original_across_styles() {
        let facts = Facts { name: "Gold".into(), ..Facts::default() };
        let rules = "Style Marker\n SetName {Blue}{Name}\n ChatNotify True\n\
                     Show\n SetName {Name} ({Sockets})\n SetStyle Marker\n Continue\n\
                     Show\n SetName {Red}{Name}\n SetName {Name}";
        let filter = Filter::parse(rules.as_bytes()).unwrap();
        let full = "\u{ff}c1\u{ff}c3Gold";
        assert_eq!(filter.evaluate(&facts).unwrap().name.as_deref(), Some(full));
        let out = filter.evaluate_for_runtime(&facts).unwrap();
        assert_eq!(out.name, None);
        assert_eq!(out.color.as_deref(), Some("blue"));
        assert_eq!(out.alert.as_deref(), Some(full));

        for (actions, expected) in [
            ("SetName Gold\n SetName {Name}", "Gold"),
            ("SetName Pile {Name}\n SetName {Blue}{Name}", "\u{ff}c3Pile Gold"),
            ("SetName {Blue}{Name}\n SetName [{Name}]", "[\u{ff}c3Gold]"),
            ("SetName {Name}{Name}", "GoldGold"),
        ] {
            let text = format!("Show\n {actions}\n ChatNotify True");
            let out = Filter::parse(text.as_bytes()).unwrap().evaluate_for_runtime(&facts).unwrap();
            assert_eq!(out.name.as_deref(), Some(expected));
            assert_eq!(out.alert, out.name);
            assert_eq!(out.color, None);
        }
    }

    #[test]
    fn raw_color_markup_cannot_erase_the_label() {
        let out = run("Show\n SetName {Red}|c00FF0000|r\n Glow True", &Facts::default()).unwrap();
        assert_eq!(out.name, None);
        assert!(out.glow);
    }

    #[test]
    fn styles_names_and_terminal_overrides() {
        let f = Facts {
            code: "r24".into(),
            name: "Ist Rune".into(),
            types: vec!["Rune".into()],
            ..Default::default()
        };
        let result = run("\u{feff}# marker\r\nStyle Marker\r\n SetName {Gold}{Rune Number}: {Name}\n ChatNotify True\n Glow True\n Sound item_gold\nShow\n Class Rune\n Rune in Pul-Lo\n SetStyle Marker\nContinue\nShow\n Code r23, r24 # selected\n SetName [{Name}]\nHide",&f).unwrap();
        assert_eq!(result.show, Some(true));
        assert_eq!(result.name.as_deref(), Some("[\u{ff}c424: Ist Rune]"));
        assert_eq!(result.alert, result.name);
        assert!(result.glow);
        assert_eq!(result.sound.as_deref(), Some("item_gold"));
        assert_eq!(run("Hide\n Rune >= Vex Rune", &f), None);
    }

    #[test]
    fn confirmed_inputs_only() {
        let mut f = Facts {
            code: "abc".into(),
            name: "Named".into(),
            base_name: Some("Long Blade".into()),
            tier: Some("elite".into()),
            rarity: Some("hiQuality".into()),
            weapon: Some(true),
            armor: Some(false),
            ethereal: Some(true),
            runeword: Some(false),
            level: Some(71),
            sockets: Some(3),
            ..Default::default()
        };
        let script = "Hide\n Type Long Blade, War Bow\n Rarity Superior\n Quality >= Exceptional\n Weapon True\n Armor False\n Runeword False\n Ethereal True\n ItemLevel > 70\n Sockets in 2-4\n Stats \"Strength\" >= 3 and Stat(105, 0) != 0";
        f.stats.insert(0, 3);
        assert_eq!(run(script, &f), None);
        f.stats.insert(105, 10);
        assert_eq!(run(script, &f).unwrap().show, Some(false));
        assert_eq!(
            run("Show\n SetName {Name} ({Sockets})", &f)
                .unwrap()
                .name
                .as_deref(),
            Some("Named (3)")
        );
        f.sockets = None;
        assert_eq!(run(script, &f), None);
        assert_eq!(run("Show\n Sockets != 0\nHide", &f), None);
        assert_eq!(run("Hide\n Identified False", &f), None);
        assert_eq!(run("Hide", &Facts::default()), None);
    }

    #[test]
    fn gold_and_stats_distinguish_unknown_from_zero() {
        let mut f = Facts {
            code: "gld".into(),
            gold: Some(0),
            ..Default::default()
        };
        assert_eq!(run("Hide\n Gold <= 1", &f).unwrap().show, Some(false));
        let script = "Hide\n Stats \"All Resist\" >= 5 or Stat(80) > 10";
        for id in [39, 41, 43] {
            f.stats.insert(id, 5);
        }
        assert_eq!(run(script, &f), None);
        f.stats.insert(45, 5);
        assert_eq!(run(script, &f).unwrap().show, Some(false));
        f.stats.insert(45, 0);
        assert_eq!(run(script, &f), None);
        f.stats.insert(80, 11);
        assert_eq!(run(script, &f).unwrap().show, Some(false));
    }

    #[test]
    fn rejects_whole_script_with_line_context() {
        for bad in [
            "Sockets in 5-2",
            "Stats Stat(5,1) > 0",
            "Stats ChargedSkill(5) > 1",
            "Stats \"Unknown\" > 0",
            "SetStyle absent",
            "SetName {Price}",
            "SetName {Red}",
            "SetName {Name",
            "Sound ../file",
            "Sound ../ding.wav",
            "Sound sub/ding.wav",
            "Sound C:\\ding.wav",
            "Sound .hidden.wav",
            "Sound ding.ogg",
            "Sound CON.wav",
            "Glow maybe",
            "Rarity Elite",
            "Quality Magic",
            "Type x,",
            "ItemLevel == 3",
            "MinimapIcon Unknown",
            "SetBackgroundColor 256",
            "SetBorderColor 0xZZ",
            "SetInventoryColor",
            "Defense >= typo",
            "Difficulty Inferno",
            "Width in 3-1",
            "CharacterLevel == 5",
            "Price -5",
            "Hide bogus",
            "Continue\nCode abc",
        ] {
            let error = Filter::parse(format!("Hide\n{bad}").as_bytes()).unwrap_err();
            assert!(error.contains("line "), "{error}");
        }
        assert!(Filter::parse(&[0xff]).is_err());
        assert!(Filter::parse(&vec![b' '; 256 * 1024 + 1]).is_err());
        assert!(Filter::parse("Hide\n".repeat(1025).as_bytes()).is_err());
    }

    #[test]
    fn aggregates_require_confirmed_operands_and_distinguish_zero() {
        let mut f = Facts {
            code: "abc".into(),
            ..Default::default()
        };
        f.stats.insert(0, 7);
        let script = "Hide\n Stats Min(Stat(0),Stat(1,0)) = 7 and MinIn(\"Strength\", \"Energy\") = 0 and Max(Stat(0),Stat(1)) = 7";
        assert_eq!(run(script, &f), None);
        f.stats.insert(1, 0);
        assert_eq!(run(script, &f).unwrap().show, Some(false));
        assert!(Filter::parse(b"Hide\nStats Min(Min(Stat(1))) > 0").is_err());
    }

    #[test]
    fn unrendered_actions_keep_styles_and_report_physical_lines() {
        let script = b"# note\r\n\r\nStyle Beacon\r\nMinimapIcon Dark Green\nSetBorderColor 0x02\nSetInventoryColor 17\nSetBackgroundColor Blue\nSetDescription {Description}!\nSetName !{Name}\nChatNotify True\nShow\nSetStyle Beacon\nMinimapIcon 0";
        let (filter, warnings) = Filter::parse_with_diagnostics(script).unwrap();
        assert_eq!(warnings.0.len(), 5);
        let (line, count, _) = warnings.0["minimapicon"];
        assert_eq!((line, count), (4, 2));
        let result = filter
            .evaluate(&Facts {
                code: "abc".into(),
                name: "Token".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(result.name.as_deref(), Some("!Token"));
        assert_eq!(result.alert, result.name);
        assert!(!result.glow);
        for bad in [
            "MinimapIcon Red",
            "Show\nContinue\nSetDescription text",
            "Show\nSetBorderColor Red\nNewCondition True",
        ] {
            assert!(Filter::parse(bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn dimensions_character_level_and_difficulty_use_confirmed_facts() {
        let mut f = Facts {
            code: "abc".into(),
            size: Some([2, 3]),
            level: Some(5),
            character_level: Some(41),
            ..Default::default()
        };
        let (filter, diagnostics) = Filter::parse_with_diagnostics(
            b"Hide\nWidth 2\nHeight 3\nCharacterLevel in 40-42\nDifficulty >= Nightmare",
        )
        .unwrap();
        assert!(diagnostics.0.is_empty());
        for (index, name) in ["Normal", "Nightmare", "Hell"].into_iter().enumerate() {
            f.difficulty = Some(index);
            assert_eq!(
                run(&format!("Show\nDifficulty {name}"), &f).unwrap().show,
                Some(true)
            );
            assert_eq!(
                filter.evaluate(&f).and_then(|o| o.show),
                (index >= 1).then_some(false)
            );
        }
        f.size = Some([3, 2]);
        assert_eq!(filter.evaluate(&f), None);
        f.size = Some([2, 3]);
        f.character_level = Some(43);
        assert_eq!(filter.evaluate(&f), None);
        f.difficulty = Some(3);
        assert_eq!(run("Show\nDifficulty <= Hell\nHide", &f), None);
    }

    #[test]
    fn defense_is_the_identified_armor_total_even_when_flat_stat_differs() {
        let mut f = Facts {
            code: "cap".into(),
            armor: Some(true),
            identified: Some(true),
            defense: Some(158),
            ..Default::default()
        };
        f.stats.insert(31, 7);
        let script = "Hide\nDefense in 150-160\nStats \"Defense\" = 7";
        assert_eq!(run(script, &f).unwrap().show, Some(false));
        assert_eq!(run("Hide\nDefense = 7", &f), None);
        for id in [Some(false), None] {
            f.identified = id;
            assert_eq!(run(script, &f), None);
            assert_eq!(run("Show\nDefense != 5\nHide", &f), None);
        }
    }

    #[test]
    fn unavailable_inputs_cannot_authorize_hiding() {
        let mut f = Facts {
            code: "abc".into(),
            ..Default::default()
        };
        f.stats.insert(31, 5);
        for (condition, warning_count) in [
            ("Defense != 5", 0),
            ("Defense = 5", 0),
            ("Price > 1", 1),
            ("Height != 2", 0),
            ("Width != 1", 0),
            ("Difficulty >= Nightmare", 0),
            ("CharacterLevel in 1-50", 0),
        ] {
            let script = format!("Show\n{condition}\nHide");
            let (filter, warnings) = Filter::parse_with_diagnostics(script.as_bytes()).unwrap();
            assert_eq!(warnings.0.len(), warning_count);
            assert_eq!(filter.evaluate(&f), None);
            assert_eq!(run(&format!("Hide\n{condition}"), &f), None);
            assert_eq!(
                run(&format!("Show\nCode xyz\n{condition}\nHide"), &f)
                    .unwrap()
                    .show,
                Some(false)
            );
        }
    }

    #[test]
    fn weights_accumulate_across_styles_and_reset_for_each_item() {
        let script = "Style Score\nWeight Stat(0, 0)*3\nWeight MinIn(Stat(1), Stat(2)) * -2\nHide\nHasWeight 0\nSetStyle Score\nContinue\nHide\nWeight \"Magic Find\"\nContinue\nShow\nHasWeight = 11\nHide";
        let filter = Filter::parse(script.as_bytes()).unwrap();
        let mut f = Facts {
            code: "abc".into(),
            ..Default::default()
        };
        f.stats.extend([(0, 4), (1, 3), (2, 2), (80, 3)]);
        assert_eq!(filter.evaluate(&f).unwrap().show, Some(true));
        f.stats.insert(80, 2);
        assert_eq!(filter.evaluate(&f).unwrap().show, Some(false));
        f.stats.remove(&1);
        assert_eq!(filter.evaluate(&f), None);
    }

    #[test]
    fn possible_continued_show_does_not_outlive_a_later_confirmed_hide() {
        let f = Facts { code: "uit".into(), name: "Monarch".into(), ..Default::default() };
        let continued = "Show\n Sockets >= 4\n SetName {Gold}{Name}\n Continue\n";
        let filter = Filter::parse(format!("{continued}Hide\n Code uit").as_bytes()).unwrap();
        for out in [filter.evaluate(&f), filter.evaluate_for_runtime(&f)] {
            assert_eq!(out.unwrap().show, Some(false));
        }
        // An earlier confirmed continued block does not change that.
        let filter = Filter::parse(
            format!("Show\n Code uit\n SetName [{{Name}}]\n Continue\n{continued}Hide").as_bytes(),
        ).unwrap();
        assert_eq!(filter.evaluate_for_runtime(&f).unwrap().show, Some(false));
        // With no later decision, or a terminal possible Show, it still protects.
        let open = Filter::parse(continued.as_bytes()).unwrap();
        assert_eq!(open.evaluate_for_runtime(&f).unwrap().show, Some(true));
        let terminal = Filter::parse(b"Show\n Sockets >= 4\nHide\n Code uit").unwrap();
        assert_eq!(terminal.evaluate_for_runtime(&f).unwrap().show, Some(true));
        assert_eq!(terminal.evaluate(&f), None);
    }

    #[test]
    fn unknown_and_overflowing_weights_protect_possible_show() {
        let mut f = Facts {
            code: "abc".into(),
            ..Default::default()
        };
        f.stats.extend([(0, i64::MAX), (1, 1), (2, i64::MIN)]);
        for block in [
            "Weight Stat(0) * 2",
            "Weight Stat(2) * -1",
            "Weight Stat(0)\nWeight Stat(1)",
            "Weight Stat(7) * 0\nWeight Stat(1)",
            "Identified True\nWeight Stat(1)",
            "Weight Stat(7)\nWeight Stat(1)",
        ] {
            let script = format!("Hide\n{block}\nContinue\nShow\nHasWeight >= 10\nHide");
            assert_eq!(run(&script, &f), None, "{block}");
        }
        assert_eq!(
            run(
                "Hide\nCode xyz\nWeight Stat(7)\nContinue\nHide\nHasWeight 0",
                &f
            )
            .unwrap()
            .show,
            Some(false)
        );
    }

    #[test]
    fn weight_syntax_and_expansion_are_bounded() {
        for bad in [
            "Weight (Stat(1))",
            "Weight Stat(1) + Stat(2)",
            "Weight Stat(1) * 1 * 2",
            "Weight Stat(1) * 9223372036854775808",
            "Weight Stat(2, 1)",
            "HasWeight == 1",
            "HasWeight 1.5",
        ] {
            let error = Filter::parse(format!("Show\n{bad}").as_bytes()).unwrap_err();
            assert!(error.contains("line 2:"), "{error}");
        }
        let args = vec!["Stat(0)"; 17].join(",");
        assert!(
            Filter::parse(format!("Show\nWeight Max({args})").as_bytes())
                .unwrap_err()
                .contains("16 stat inputs")
        );
        let mut script = format!(
            "Style Score\n{}{}",
            "Weight Stat(1)\n".repeat(16),
            "Show\nSetStyle Score\n".repeat(64)
        );
        assert!(Filter::parse(script.as_bytes()).is_ok());
        script.push_str("Show\nSetStyle Score");
        assert!(
            Filter::parse(script.as_bytes())
                .unwrap_err()
                .contains("1024 expanded")
        );
    }

    #[test]
    fn substitution_is_literal_and_bounded() {
        let f = Facts {
            code: "abc".into(),
            name: "{Sockets}".into(),
            ..Default::default()
        };
        let script = "Show\n SetName {Name}{Name}\n Continue\n".repeat(20);
        let label = run(&script, &f).unwrap().name.unwrap();
        assert!(label.starts_with("{Sockets}{Sockets}"));
        assert!(label.len() <= MAX_TEXT);
    }
}
