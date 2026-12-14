//! Ground-label subset of BH Advanced Item Display.
//! https://github.com/planqi/slashdiablo-maphack/wiki/Advanced-Item-Display
//! https://github.com/youbetterdont/slashdiablo-maphack/wiki/BH-1.9.9-Pre-release-Notes
//! MAP requests a local alert (no automap drawing). SOUND and GLOW are local extensions.
use super::{Facts, advanced::Outcome};

const MAX_BYTES: usize = 512 * 1024;
const MAX_RULES: usize = 4096;
const MAX_LINE: usize = 4096;
const MAX_LABEL: usize = 512;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    rules: Vec<Rule>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    condition: Expr,
    action: Action,
}

impl Filter {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err("BH file exceeds 512 KiB".into());
        }
        let text = std::str::from_utf8(bytes).map_err(|_| "BH file must be UTF-8")?;
        let mut rules = Vec::new();
        for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let error = |reason: &str| format!("BH line {}: {reason}", i + 1);
            let line = raw.split_once("//").map_or(raw, |(s, _)| s).trim();
            if line.is_empty() {
                continue;
            }
            if line.len() > MAX_LINE || line.chars().any(|c| c.is_control() && c != '\t') {
                return Err(error("line too long or contains control characters"));
            }
            let Some(rest) = line.strip_prefix("ItemDisplay") else {
                // A full BH.cfg can contain unrelated key bindings and indexed settings.
                if is_unrelated_setting(line) {
                    continue;
                }
                return Err(error("expected ItemDisplay[conditions]: action"));
            };
            if rules.len() >= MAX_RULES {
                return Err(error("too many ItemDisplay rules"));
            }
            let (condition, tail) = rest
                .trim_start()
                .strip_prefix('[')
                .and_then(|s| s.split_once(']'))
                .ok_or_else(|| error("expected [conditions]"))?;
            let action = tail
                .trim_start()
                .strip_prefix(':')
                .ok_or_else(|| error("expected ':'"))?;
            rules.push(Rule {
                condition: Expr::parse(condition).map_err(|e| error(&e))?,
                action: Action::parse(action.trim()).map_err(|e| error(&e))?,
            });
        }
        if rules.is_empty() {
            return Err("no ItemDisplay rules in BH file".into());
        }
        Ok(Self { rules })
    }

    pub fn evaluate(&self, item: &Facts) -> Option<Outcome> {
        self.evaluate_inner(item, false)
    }

    pub(super) fn evaluate_for_runtime(&self, item: &Facts) -> Option<Outcome> {
        self.evaluate_inner(item, true)
    }

    fn evaluate_inner(&self, item: &Facts, runtime: bool) -> Option<Outcome> {
        if item.code.is_empty() {
            return None;
        }
        let mut out = Outcome::default();
        let mut possible_whitelist = false;
        let mut possible_show = false;
        // Keep the expanded name for later rules and alerts. At the display
        // boundary, a pass-through must retain the renderer's amount/base line.
        let mut original = true;
        let mut tint = None;
        let mut notify = None;
        let mut map = false;
        for rule in &self.rules {
            match rule.condition.test(item) {
                Some(false) => continue,
                None => {
                    // A continued name alone cannot override a later Hide.
                    let action = &rule.action;
                    possible_show |= !action.hide;
                    possible_whitelist |= !action.hide && (!action.more || action.map);
                    continue;
                }
                Some(true) => {}
            }
            let a = &rule.action;
            if a.hide {
                // BH 1.9.9: a continued name can still be blocked. MAP
                // whitelists the item even when the rule continues.
                // Returning None here would let a native Hide suppress a drop
                // protected by a possible BH exception. Only protect visibility,
                // never run the unconfirmed rule's actions.
                possible_show = false; // A continued name alone cannot defeat this Hide.
                if possible_whitelist {
                    out.show = Some(true);
                }
                // An unknown continued rule without MAP cannot stop this Hide in
                // either branch, so it must not keep an earlier confirmed Show.
                if !map && !possible_whitelist {
                    return Some(Outcome {
                        show: Some(false),
                        ..Default::default()
                    });
                }
                break;
            }
            out.show = Some(true);
            if let Some(label) = a.render(item, out.name.as_deref().unwrap_or(&item.name)) {
                if runtime && original {
                    use super::advanced::{LabelPart, original_label};
                    match original_label(a.parts.iter().map(|part| match part {
                        Part::Name => LabelPart::Name,
                        Part::Literal(text) => LabelPart::Literal(text),
                        Part::Tint(key) => LabelPart::Tint(key),
                        _ => LabelPart::Other,
                    })) {
                        // Wrapping a previous tint puts it closest to the name.
                        Some(Some(key)) => { tint.get_or_insert_with(|| key.to_owned()); }
                        Some(None) => {}
                        None => original = false,
                    }
                }
                out.name = Some(label);
            }
            out.glow |= a.glow;
            if a.sound.is_some() {
                out.sound.clone_from(&a.sound);
            }
            map |= a.map;
            if let Some(n) = a.notify
                && !matches!(notify, Some(Notify::Color(_)))
            {
                notify = Some(n);
            }
            if !a.more {
                break;
            }
        }
        // With no terminal BH decision, a possible Show still protects
        // against the native profile. Never synthesize its other actions.
        if runtime && possible_show && out.show.is_none() {
            out.show = Some(true);
        }
        out.show?;
        let label = out.name.as_deref().unwrap_or(&item.name);
        if label.len() <= MAX_LABEL && super::advanced::has_label_text(label) {
            out.alert = match notify {
                Some(Notify::Color(c)) => Some(format!(
                    "ÿc{c}{}",
                    crate::wire::chat_view::strip_colors(label)
                )),
                Some(Notify::Default) => Some(label.into()),
                None if map => Some(label.into()),
                _ => None,
            };
        }
        if runtime && original {
            out.name = None;
            out.color = tint;
        }
        Some(out)
    }
}

fn is_unrelated_setting(line: &str) -> bool {
    let Some((raw_key, _)) = line.split_once(':') else {
        return false;
    };
    let key = raw_key.trim();
    if key.is_empty() || key.to_ascii_lowercase().contains("itemdisplay") {
        return false;
    }
    match key.split_once('[') {
        None => !key.contains(']'),
        Some((name, rest)) => {
            let name = name.trim();
            !name.is_empty()
                && !name.contains(']')
                && rest
                    .strip_suffix(']')
                    .is_some_and(|inner| !inner.trim().is_empty() && !inner.contains(['[', ']']))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Expr {
    All(Vec<Self>),
    Any(Vec<Self>),
    Not(Box<Self>),
    Code(String),
    Quality(&'static str),
    Tier(&'static str),
    Type(&'static str),
    Flag(&'static str),
    Compare(Field, Op, i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Expr {
    fn parse(s: &str) -> Result<Self, String> {
        let spaced = s.replace('(', " ( ").replace(')', " ) ");
        let mut tokens = Vec::new();
        for mut word in spaced.split_whitespace() {
            while word.starts_with('!') && !word.starts_with("!=") {
                tokens.push("!");
                word = &word[1..];
            }
            if !word.is_empty() {
                tokens.push(word);
            }
        }
        if tokens.len() > 256 {
            return Err("too many condition tokens".into());
        }
        if tokens.is_empty() {
            return Ok(Self::All(vec![]));
        }
        let mut input = tokens.as_slice();
        let expr = Self::group(&mut input, 0)?;
        if !input.is_empty() {
            return Err("unexpected ')'".into());
        }
        Ok(expr)
    }

    // AND (including adjacency) binds more tightly than OR.
    fn group(input: &mut &[&str], depth: usize) -> Result<Self, String> {
        if depth > 16 {
            return Err("condition nesting exceeds 16".into());
        }
        let mut alternatives = Vec::new();
        let mut terms = Vec::new();
        loop {
            let mut negate = false;
            while input.first() == Some(&"!") {
                negate = !negate;
                *input = &input[1..];
            }
            let (&word, rest) = input.split_first().ok_or("missing condition")?;
            *input = rest;
            let mut term = match word {
                "(" => {
                    let inner = Self::group(input, depth + 1)?;
                    if input.first() != Some(&")") {
                        return Err("missing ')'".into());
                    }
                    *input = &input[1..];
                    inner
                }
                ")" | "AND" | "OR" => return Err(format!("unexpected {word}")),
                _ => {
                    if let [op @ ("=" | "!=" | "<" | ">" | "<=" | ">="), n, tail @ ..] = *input {
                        *input = tail;
                        Self::atom(&format!("{word}{op}{n}"))?
                    } else {
                        Self::atom(word)?
                    }
                }
            };
            if negate {
                term = Self::Not(Box::new(term));
            }
            terms.push(term);
            match input.first().copied() {
                None | Some(")") => break,
                Some("OR") => {
                    alternatives.push(Self::All(std::mem::take(&mut terms)));
                    *input = &input[1..];
                }
                Some("AND") => *input = &input[1..],
                _ => {}
            }
        }
        if alternatives.is_empty() {
            return Ok(Self::All(terms));
        }
        alternatives.push(Self::All(terms));
        Ok(Self::Any(alternatives))
    }

    fn atom(word: &str) -> Result<Self, String> {
        for (symbol, op) in [
            ("<=", Op::Le),
            (">=", Op::Ge),
            ("!=", Op::Ne),
            ("=", Op::Eq),
            ("<", Op::Lt),
            (">", Op::Gt),
        ] {
            if let Some((key, n)) = word.split_once(symbol) {
                return Ok(Self::Compare(
                    Field::parse(key)?,
                    op,
                    n.parse()
                        .map_err(|_| format!("invalid comparison {word}"))?,
                ));
            }
        }
        Ok(match word {
            "INF" => Self::Quality("lowQuality"),
            "SUP" => Self::Quality("hiQuality"),
            "MAG" => Self::Quality("magic"),
            "RARE" => Self::Quality("rare"),
            "SET" => Self::Quality("set"),
            "UNI" => Self::Quality("unique"),
            "NORM" => Self::Tier("normal"),
            "EXC" => Self::Tier("exceptional"),
            "ELT" => Self::Tier("elite"),
            "NMAG" => Self::Flag("NMAG"),
            "ETH" => Self::Flag("ETH"),
            "ID" => Self::Flag("ID"),
            "RW" => Self::Flag("RW"),
            "WEAPON" => Self::Flag("WEAPON"),
            "ARMOR" => Self::Flag("ARMOR"),
            "RUNE" => Self::Type("rune"),
            "GEM" => Self::Type("gem"),
            "GOLD" => Self::Code("gld".into()),
            "DRU" | "CL1" => Self::Type("pelt"),
            "BAR" | "CL2" => Self::Type("phlm"),
            "DIN" | "CL3" => Self::Type("ashd"),
            "NEC" | "CL4" => Self::Type("head"),
            "SIN" | "CL5" => Self::Type("h2h"),
            "SOR" | "CL6" => Self::Type("orb"),
            "ZON" | "CL7" => Self::Type("amaz"),
            "AXE" | "WP1" => Self::Type("axe"),
            "MACE" | "WP2" => Self::Type("mace"),
            "SWORD" | "WP3" => Self::Type("swor"),
            "DAGGER" | "WP4" => Self::Type("knif"),
            "THROWING" | "WP5" => Self::Type("thro"),
            "JAV" | "WP6" => Self::Type("jave"),
            "SPEAR" | "WP7" => Self::Type("spea"),
            "POLEARM" | "WP8" => Self::Type("pole"),
            "BOW" | "WP9" => Self::Type("bow"),
            "XBOW" | "XBOX" | "WP10" => Self::Type("xbow"),
            "STAFF" | "WP11" => Self::Type("staf"),
            "WAND" | "WP12" => Self::Type("wand"),
            "SCEPTER" | "WP13" => Self::Type("scep"),
            "HELM" | "EQ1" => Self::Type("helm"),
            "CHEST" | "EQ2" => Self::Type("tors"),
            "SHIELD" | "EQ3" => Self::Type("shld"),
            "GLOVES" | "EQ4" => Self::Type("glov"),
            "BOOTS" | "EQ5" => Self::Type("boot"),
            "BELT" | "EQ6" => Self::Type("belt"),
            "CIRC" | "EQ7" => Self::Type("circ"),
            _ if word.len() == 3
                && word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) =>
            {
                Self::Code(word.into())
            }
            _ => return Err(format!("unsupported condition {word}")),
        })
    }

    fn test(&self, item: &Facts) -> Option<bool> {
        Some(match self {
            Self::All(parts) | Self::Any(parts) => {
                let any = matches!(self, Self::Any(_));
                let mut result = Some(!any);
                for part in parts {
                    match part.test(item) {
                        Some(v) if v == any => return Some(any),
                        None => result = None,
                        _ => {}
                    }
                }
                return result;
            }
            Self::Not(inner) => !inner.test(item)?,
            Self::Code(code) => code == &item.code,
            // Confirmed non-equipment (runes, gems, potions) has no tier at all.
            Self::Tier(tier) => match item.tier.as_deref() {
                Some(actual) => actual == *tier,
                None if item.equipment == Some(false) => false,
                None => return None,
            },
            Self::Quality(q) => item.rarity.as_deref()? == *q,
            Self::Type(kind) => return has_type(item, kind),
            Self::Flag(flag) => {
                return match *flag {
                    "ETH" => item.ethereal,
                    "ID" => item.identified,
                    "RW" => item.runeword,
                    "WEAPON" => item.weapon,
                    "ARMOR" => item.armor,
                    "NMAG" => Some(matches!(
                        item.rarity.as_deref()?,
                        "normal" | "lowQuality" | "hiQuality"
                    )),
                    _ => None,
                };
            }
            Self::Compare(field, op, n) => {
                match field {
                    Field::Gold if item.code != "gld" => return Some(false),
                    Field::Rune
                        if !item.code.starts_with('r')
                            || !item.code[1..].bytes().all(|b| b.is_ascii_digit()) =>
                    {
                        return Some(false);
                    }
                    Field::Gem if !has_type(item, "gem")? => return Some(false),
                    _ => {}
                }
                let value = field.read(item)?;
                match op {
                    Op::Eq => value == *n,
                    Op::Ne => value != *n,
                    Op::Lt => value < *n,
                    Op::Le => value <= *n,
                    Op::Gt => value > *n,
                    Op::Ge => value >= *n,
                }
            }
        })
    }
}

fn has_type(item: &Facts, kind: &str) -> Option<bool> {
    (!item.types.is_empty()).then(|| item.types.iter().any(|s| s == kind))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Sockets,
    Level,
    Gold,
    Rune,
    Gem,
    Stat(u16),
    Resist,
    Enhanced,
}

impl Field {
    fn parse(key: &str) -> Result<Self, String> {
        Ok(match key {
            "SOCK" | "SOCKETS" => Self::Sockets,
            "ILVL" => Self::Level,
            "GOLD" => Self::Gold,
            "RUNE" | "RUNENUM" => Self::Rune,
            "GEM" => Self::Gem,
            "RES" => Self::Resist,
            "ED" => Self::Enhanced,
            "STR" => Self::Stat(0),
            "DEX" => Self::Stat(2),
            "LIFE" => Self::Stat(7),
            "MANA" => Self::Stat(9),
            "MINDMG" => Self::Stat(21),
            "MAXDMG" => Self::Stat(22),
            "FRES" => Self::Stat(39),
            "LRES" => Self::Stat(41),
            "CRES" => Self::Stat(43),
            "PRES" => Self::Stat(45),
            "REPLIFE" => Self::Stat(74),
            "GFIND" => Self::Stat(79),
            "MFIND" => Self::Stat(80),
            "IAS" => Self::Stat(93),
            "FRW" => Self::Stat(96),
            "FHR" => Self::Stat(99),
            "FBR" => Self::Stat(102),
            "FCR" => Self::Stat(105),
            "DTM" => Self::Stat(114),
            "ALLSK" => Self::Stat(127),
            "MAEK" => Self::Stat(138),
            "REPAIR" => Self::Stat(252),
            "REPQUANT" => Self::Stat(253),
            _ => {
                let digits = key
                    .strip_prefix("STAT-")
                    .or_else(|| key.strip_prefix("STAT"))
                    .ok_or_else(|| format!("unsupported field {key}"))?;
                let id = digits
                    .parse::<u16>()
                    .ok()
                    .filter(|n| *n < 511 && digits.bytes().all(|b| b.is_ascii_digit()))
                    .ok_or_else(|| format!("invalid stat {key}"))?;
                Self::Stat(id)
            }
        })
    }

    fn read(self, item: &Facts) -> Option<i64> {
        let stat = |id| item.stats.get(&id).copied();
        Some(match self {
            Self::Sockets => item.sockets?.into(),
            Self::Level => item.level?.into(),
            Self::Gold => item.gold?.into(),
            Self::Rune => {
                let digits = item.code.strip_prefix('r')?;
                if digits.len() != 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                digits.parse().ok().filter(|n| (1..=33).contains(n))?
            }
            Self::Gem => {
                let grades = ["gem0", "gem1", "gem2", "gem3", "gem4"];
                grades
                    .iter()
                    .position(|g| has_type(item, g) == Some(true))? as i64
                    + 1
            }
            Self::Stat(id) => stat(id)?,
            Self::Resist => stat(39)?.min(stat(41)?).min(stat(43)?).min(stat(45)?),
            Self::Enhanced if item.armor == Some(true) => stat(16)?,
            Self::Enhanced if item.weapon == Some(true) => stat(17)?,
            Self::Enhanced => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Notify {
    Default,
    Color(char),
    Dead,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Literal(String),
    Tint(String),
    Name,
    Base,
    RuneName,
    Code,
    Value(Field),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Action {
    hide: bool,
    more: bool,
    map: bool,
    glow: bool,
    sound: Option<String>,
    notify: Option<Notify>,
    parts: Vec<Part>,
}

impl Action {
    fn parse(mut text: &str) -> Result<Self, String> {
        if text.contains(['{', '}', 'ÿ', '\t']) {
            return Err("unsupported description, raw color or tab in label".into());
        }
        let mut a = Self {
            hide: text.is_empty(),
            ..Self::default()
        };
        while !text.is_empty() {
            if a.parts.len() >= 128 {
                return Err("too many label parts".into());
            }
            let Some(rest) = text.strip_prefix('%') else {
                let end = text.find('%').unwrap_or(text.len());
                a.parts.push(Part::Literal(text[..end].into()));
                text = &text[end..];
                continue;
            };
            let (raw, tail) = rest.split_once('%').ok_or("unterminated %action%")?;
            text = tail;
            let key = raw.to_ascii_uppercase();
            match key.as_str() {
                "" => a.parts.push(Part::Literal("%".into())),
                "NAME" => a.parts.push(Part::Name),
                "BASE" | "BASENAME" => a.parts.push(Part::Base),
                "RUNENAME" => a.parts.push(Part::RuneName),
                "CODE" => a.parts.push(Part::Code),
                "CONTINUE" => a.more = true,
                "GLOW" => a.glow = true,
                "MAP" => a.map = true,
                "NOTIFY" => a.notify = Some(Notify::Default),
                "NOTIFY-DEAD" => a.notify = Some(Notify::Dead),
                key if key.starts_with("NOTIFY-") => {
                    let index = &key[7..];
                    if index.len() != 1 || !matches!(index.as_bytes()[0], b'0'..=b'5' | b'8' | b'9')
                    {
                        return Err(format!("unsupported notification color {index}"));
                    }
                    a.notify = Some(Notify::Color(index.as_bytes()[0] as char));
                }
                key if key.starts_with("SOUND-") => {
                    let sound = &raw[6..];
                    if sound.is_empty()
                        || sound.len() > 128
                        || !sound
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    {
                        return Err("expected an installed sound key".into());
                    }
                    a.sound = Some(sound.into());
                }
                key => {
                    if super::advanced::color_code(key).is_some() {
                        a.parts.push(Part::Tint(key.into()));
                    } else {
                        let field =
                            Field::parse(key).map_err(|_| format!("unsupported action %{raw}%"))?;
                        a.parts.push(Part::Value(field));
                    }
                }
            }
        }
        Ok(a)
    }

    fn render(&self, item: &Facts, name: &str) -> Option<String> {
        let mut text = String::new();
        for part in &self.parts {
            let number;
            let value: &str = match part {
                Part::Name => name,
                Part::Code => &item.code,
                Part::Base => item.base_name.as_deref()?,
                Part::RuneName => {
                    Field::Rune.read(item)?;
                    let base = item.base_name.as_deref().unwrap_or(&item.name);
                    base.strip_suffix(" Rune").unwrap_or(base)
                }
                Part::Literal(s) => s,
                Part::Tint(key) => super::advanced::color_code(key)?,
                Part::Value(field) => {
                    number = field.read(item)?.to_string();
                    &number
                }
            };
            if matches!(part, Part::Name | Part::Base | Part::RuneName)
                && !super::advanced::has_label_text(value)
            {
                return None;
            }
            if value.len() > MAX_LABEL - text.len() {
                return None;
            }
            text.push_str(value);
        }
        super::advanced::has_label_text(&text).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> Facts {
        Facts {
            code: "rin".into(),
            name: "Ring".into(),
            rarity: Some("rare".into()),
            level: Some(81),
            identified: Some(true),
            stats: [(105, 10), (39, 25)].into(),
            ..Default::default()
        }
    }

    fn evaluate(text: &str, item: &Facts) -> Option<Outcome> {
        Filter::parse(text.as_bytes()).unwrap().evaluate(item)
    }

    #[test]
    fn formatting_only_action_keeps_the_previous_name() {
        let out = evaluate(
            "ItemDisplay[rin]: Ring!%CONTINUE%\nItemDisplay[rin]: %RED%|C00FF0000|R%GLOW%",
            &item(),
        )
        .unwrap();
        assert_eq!(out.name.as_deref(), Some("Ring!"));
        assert!(out.glow);
    }

    #[test]
    fn missing_text_does_not_turn_a_template_into_punctuation() {
        for missing in ["", "  ", "|c00FF0000|r"] {
            let mut ring = item();
            ring.name = missing.into();
            ring.base_name = Some(missing.into());
            let out = evaluate("ItemDisplay[rin]: [%NAME%]%NOTIFY%%GLOW%", &ring).unwrap();
            assert_eq!(out.name, None);
            assert_eq!(out.alert, None);
            assert!(out.glow);
            let out = evaluate(
                "ItemDisplay[rin]: First%CONTINUE%\nItemDisplay[]: [%BASE%]%CONTINUE%\n\
                 ItemDisplay[]: %NAME% [%SOCKETS%]%CONTINUE%\nItemDisplay[]: %NAME%!",
                &ring,
            ).unwrap();
            assert_eq!(out.name.as_deref(), Some("First!"));
        }
    }

    #[test]
    fn unresolved_exception_at_end_protects_only_runtime_visibility() {
        use super::super::{Decision, native, store};

        let mut settings = store::Settings {
            enabled: true,
            advanced_enabled: true,
            ..Default::default()
        };
        settings.native.rules = vec![native::Rule::for_code("Ring", "rin", true, false).unwrap()];
        let mut ring = item();
        ring.equipment = Some(true);
        for tail in ["", "%CONTINUE%", "%MAP%%CONTINUE%"] {
            let rules = format!("ItemDisplay[rin !(ETH OR SOCK>0)]: [%NAME%]%GLOW%%NOTIFY%%SOUND-item_ring%{tail}");
            let filter = Filter::parse(rules.as_bytes()).unwrap();
            ring.ethereal = Some(false);
            ring.sockets = None;
            assert_eq!(filter.evaluate(&ring), None);
            settings.plugin = Some(store::Plugin::Bh(filter));
            let out = Decision::evaluate(&settings, &ring);
            assert!(out.visible);
            assert!(!out.glow && out.name.is_none() && out.sound.is_none() && out.alert.is_none());
            ring.ethereal = Some(true);
            assert!(!Decision::evaluate(&settings, &ring).visible);
            ring.ethereal = Some(false);
            ring.sockets = Some(0);
            let out = Decision::evaluate(&settings, &ring);
            assert!(out.visible && out.glow);
            assert_eq!(out.name.as_deref(), Some("[Ring]"));
        }
        for rule in [
            "ItemDisplay[!ETH]:",
            "ItemDisplay[!ETH]: %NAME%%CONTINUE%\nItemDisplay[]:",
        ] {
            ring.ethereal = None;
            settings.plugin = Some(store::Plugin::parse(rule.as_bytes()).unwrap());
            assert!(!Decision::evaluate(&settings, &ring).visible);
        }
    }

    #[test]
    fn config_order_colors_and_notifications() {
        let config = "\u{feff}Other Setting: 1\r\n\
            ItemDisplay[(amu OR rin) RARE ID FCR>=10]: %RED%%NAME% %STAT-39%%CONTINUE% // more\n\
            ItemDisplay[!ETH OR ILVL>80]: %NAME% %BLUE%[%CODE%]%MAP%%notify-2%%SOUND-Drop_1%%GLOW%\n\
            ItemDisplay[]:";
        let out = evaluate(config, &item()).unwrap();
        assert_eq!(out.name.as_deref(), Some("ÿc1Ring 25 ÿc3[rin]"));
        assert_eq!(out.alert.as_deref(), Some("ÿc2Ring 25 [rin]"));
        assert_eq!(out.sound.as_deref(), Some("Drop_1"));
        assert_eq!(out.show, Some(true));
        assert!(out.glow);
    }

    #[test]
    fn missing_inputs_never_become_zero_or_negated_matches() {
        for condition in [
            "!ETH",
            "!(SOCK>0)",
            "STAT42=0",
            "!RES<10",
            "ELT",
            "!ARMOR",
            "!RW",
        ] {
            // Unknown: neither the label (true) nor the final Hide (false) applies,
            // only the possible terminal Show's protection.
            let rule = format!("ItemDisplay[{condition}]: x\nItemDisplay[]:");
            assert_eq!(
                evaluate(&rule, &item()),
                Some(Outcome { show: Some(true), ..Default::default() }),
                "{condition}"
            );
            // Both branches of an unknown Hide end hidden.
            let rule = format!("ItemDisplay[{condition}]:\nItemDisplay[]:");
            assert_eq!(evaluate(&rule, &item()).unwrap().show, Some(false), "{condition}");
        }
        assert_eq!(
            evaluate("ItemDisplay[STAT42>0]: keep\nItemDisplay[]:", &item()),
            Some(Outcome {
                show: Some(true),
                ..Default::default()
            })
        );
        assert_eq!(evaluate("ItemDisplay[]:", &Facts::default()), None);
        assert_eq!(
            evaluate("ItemDisplay[amu ETH]: keep\nItemDisplay[]:", &item())
                .unwrap()
                .show,
            Some(false)
        );
        assert_eq!(
            evaluate("ItemDisplay[rin]: %SOCKETS%\nItemDisplay[]:", &item())
                .unwrap()
                .show,
            Some(true)
        );
    }

    #[test]
    fn possible_exception_protects_against_native_hide_without_replaying_actions() {
        use super::super::{Decision, native, store};

        let mut settings = store::Settings {
            enabled: true,
            advanced_enabled: true,
            ..Default::default()
        };
        settings.native.rules = vec![native::Rule::for_code("Shields", "uit", true, false).unwrap()];
        let mut shield = Facts {
            code: "uit".into(),
            equipment: Some(true),
            name: "Monarch".into(),
            ..Default::default()
        };
        assert!(!settings.native.visible(&shield));
        for suffix in ["", "%MAP%%CONTINUE%"] {
            let rules = format!(
                "ItemDisplay[uit SOCK=4]: keep%NOTIFY%%SOUND-item_gold%%GLOW%{suffix}\nItemDisplay[uit]:"
            );
            settings.plugin = Some(store::Plugin::Bh(Filter::parse(rules.as_bytes()).unwrap()));
            shield.sockets = None;
            let decision = Decision::evaluate(&settings, &shield);
            assert!(decision.visible);
            assert_eq!(decision.name, None);
            assert_eq!(decision.alert, None);
            assert_eq!(decision.sound, None);
            assert!(!decision.glow);
            shield.sockets = Some(3);
            assert!(!Decision::evaluate(&settings, &shield).visible);
            shield.sockets = Some(4);
            let decision = Decision::evaluate(&settings, &shield);
            assert!(decision.visible && decision.glow);
            assert_eq!(decision.name.as_deref(), Some("keep"));
        }
    }

    #[test]
    fn tiers_are_false_for_confirmed_non_equipment() {
        let rune = Facts { code: "r01".into(), name: "El Rune".into(), equipment: Some(false), ..Default::default() };
        for tier in ["NORM", "EXC", "ELT"] {
            let rules = format!("ItemDisplay[{tier}]: %NAME%\nItemDisplay[]:");
            assert_eq!(evaluate(&rules, &rune).unwrap().show, Some(false), "{tier}");
            let negated = format!("ItemDisplay[!{tier}]: kept");
            assert_eq!(evaluate(&negated, &rune).unwrap().name.as_deref(), Some("kept"), "{tier}");
        }
        // Equipment, or an item whose kind is unknown, still needs a confirmed tier.
        for equipment in [Some(true), None] {
            let item = Facts { equipment, ..rune.clone() };
            let rules = "ItemDisplay[ELT]: %NAME%\nItemDisplay[]:";
            assert_eq!(evaluate(rules, &item).unwrap().name, None, "{equipment:?}");
            assert_eq!(evaluate(rules, &item).unwrap().show, Some(true), "{equipment:?}");
        }
    }

    #[test]
    fn possible_continued_name_is_not_a_map_or_terminal_exception() {
        let hidden = Some(Outcome { show: Some(false), ..Default::default() });
        let rules = "ItemDisplay[SOCK=4]: keep%CONTINUE%\nItemDisplay[]:";
        assert_eq!(evaluate(rules, &item()), hidden);
        assert_eq!(evaluate("ItemDisplay[amu]: keep", &item()), None);
        // A confirmed continued rename before the unknown rule must not survive
        // the final Hide, whether the unknown rule renames or hides.
        for middle in ["x%CONTINUE%", "", "%NAME%%GLOW%%NOTIFY%%CONTINUE%"] {
            let rules = format!(
                "ItemDisplay[rin]: %GRAY%%NAME%%NOTIFY%%SOUND-item_ring%%CONTINUE%\n\
                 ItemDisplay[SOCK>0]: {middle}\nItemDisplay[]:"
            );
            assert_eq!(evaluate(&rules, &item()), hidden, "{middle}");
        }
        // MAP or a terminal Show in the unknown rule still protects visibility.
        for middle in ["x%MAP%%CONTINUE%", "x"] {
            let rules = format!(
                "ItemDisplay[rin]: %GRAY%%NAME%%CONTINUE%\nItemDisplay[SOCK>0]: {middle}\nItemDisplay[]:"
            );
            assert_eq!(evaluate(&rules, &item()).unwrap().show, Some(true), "{middle}");
        }
    }

    #[test]
    fn equipment_and_continuation() {
        let base = Facts {
            code: "7cr".into(),
            name: "Blade".into(),
            weapon: Some(true),
            types: vec!["swor".into()],
            tier: Some("elite".into()),
            sockets: Some(4),
            ethereal: Some(false),
            runeword: Some(false),
            rarity: Some("hiQuality".into()),
            ..Default::default()
        };
        let rule = "ItemDisplay[WEAPON WP3 ELT NMAG SUP !(ETH OR RW) AND SOCK != 0]: %SOCKETS%-%NAME%%MAP%%CONTINUE%\nItemDisplay[]:";
        let out = evaluate(rule, &base).unwrap();
        assert_eq!(out.name.as_deref(), Some("4-Blade"));
        assert_eq!(out.show, Some(true));
        let unmarked = evaluate(&rule.replace("%MAP%", ""), &base).unwrap();
        assert_eq!(unmarked.show, Some(false));
        assert_eq!(unmarked.name, None);
        assert_eq!(evaluate("ItemDisplay[EXC OR SOCK=3]:", &base), None);
    }

    #[test]
    fn quantities_and_numbered_runes() {
        let rune = Facts {
            code: "r24".into(),
            name: "Ist Rune".into(),
            ..Default::default()
        };
        let out = evaluate(
            "ItemDisplay[RUNE>22]: %RUNENAME% %RUNENUM%%MAP%%notify-dead%",
            &rune,
        )
        .unwrap();
        assert_eq!(out.name.as_deref(), Some("Ist 24"));
        assert_eq!(out.alert, None);
        let gold = Facts {
            code: "gld".into(),
            gold: Some(35),
            ..Default::default()
        };
        assert_eq!(
            evaluate("ItemDisplay[GOLD<36]:", &gold).unwrap().show,
            Some(false)
        );
        assert_eq!(evaluate("ItemDisplay[GOLD<36]:", &rune), None);
    }

    #[test]
    fn malformed_and_unsupported_rules_reject_whole_file() {
        for bad in [
            "[RW OR]:",
            "[()]:",
            "[!]:",
            "[rin))]:",
            "[STAT511>0]:",
            "[CLVL>5]:",
            "[SOCK=]:",
            "[]: %PRICE%",
            "[]: %NAME",
            "[]: {hint}",
            "[]: %SOUND-../x%",
            "[]: %notify-7%",
        ] {
            let cfg = format!("ItemDisplay[]:\nItemDisplay{bad}");
            assert!(
                Filter::parse(cfg.as_bytes())
                    .unwrap_err()
                    .contains("line 2"),
                "{bad}"
            );
        }
        assert!(Filter::parse(&[0xff]).is_err());
        assert!(Filter::parse(&vec![b' '; MAX_BYTES + 1]).is_err());
        assert!(
            Filter::parse(
                format!("ItemDisplay[{}rin{}]:", "(".repeat(17), ")".repeat(17)).as_bytes()
            )
            .is_err()
        );
        assert!(Filter::parse("ItemDisplay[]:\n".repeat(MAX_RULES + 1).as_bytes()).is_err());
        let out = evaluate(
            &"ItemDisplay[]: %NAME%%NAME%%CONTINUE%\n".repeat(80),
            &item(),
        )
        .unwrap();
        assert_eq!(out.name.unwrap().len(), MAX_LABEL);
    }

    #[test]
    fn unrelated_indexed_bh_settings_are_ignored_and_malformed_lines_fail() {
        let cfg = "\u{feff}// Stock BH.cfg map and warning settings\r\n\
            Reveal Automap: True, None\r\n\
            Item Display: True\r\n\
            Missile Color[Player]: 0x97 // player missiles\r\n\
            Missile Color[Neutral]: 0x0A\r\n\
            Missile Color[Partied]: 0x84\r\n\
            Missile Color[Hostile]: 0x5B\r\n\
            Monster Color[Normal]: 0x5B\r\n\
            Monster Color[118]: 0x9B\r\n\
            Skill Warning[16]: True\r\n\
            Chat Message [1] : Note: keep colon in value\r\n\
            ItemDisplay[rin]: %NAME%\r\n";
        let out = evaluate(cfg, &item()).unwrap();
        assert_eq!(out.show, Some(true));
        assert_eq!(out.name.as_deref(), Some("Ring"));

        assert_eq!(
            Filter::parse(b"Missile Color[Player]: 0x97\n").unwrap_err(),
            "no ItemDisplay rules in BH file"
        );
        for bad in [
            "[rin]: %NAME%",
            "itemdisplay[rin]: %NAME%",
            "Missile Color[Player: 0x97",
            "Missile Color]Player[: 0x97",
            "Missile Color[Player]extra: 0x97",
            "Missile Color[]: 0x97",
            "Missile Color[   ]: 0x97",
            "Missile Color[a[b]]: 0x97",
            "Missile Color[a][b]: 0x97",
            "Foo]bar: 1",
            ": 0x97",
        ] {
            let text = format!("ItemDisplay[rin]: %NAME%\n{bad}\n");
            let err = Filter::parse(text.as_bytes()).unwrap_err();
            assert!(err.contains("line 2"), "{bad}: {err}");
        }
    }

    #[test]
    fn dark_green_token_renders_and_preserves_tint_only_passthrough() {
        let filter = Filter::parse(
            b"ItemDisplay[rin]: %DARK_GREEN%[%CODE%] %NAME%\n\
              ItemDisplay[amu]: %dark_green%%NAME%\n\
              ItemDisplay[gld]: %GREEN%%NAME%\n",
        )
        .unwrap();

        let out = filter.evaluate(&item()).unwrap();
        assert_eq!(out.name.as_deref(), Some("ÿc:[rin] Ring"));

        let amulet = Facts {
            code: "amu".into(),
            name: "Amulet".into(),
            ..Default::default()
        };
        assert_eq!(
            filter.evaluate(&amulet).unwrap().name.as_deref(),
            Some("ÿc:Amulet")
        );
        let runtime = filter.evaluate_for_runtime(&amulet).unwrap();
        assert_eq!(runtime.show, Some(true));
        assert_eq!(runtime.name, None);
        assert_eq!(runtime.color.as_deref(), Some("DARK_GREEN"));

        let gold = Facts {
            code: "gld".into(),
            name: "Gold".into(),
            ..Default::default()
        };
        assert_eq!(
            filter.evaluate(&gold).unwrap().name.as_deref(),
            Some("ÿc2Gold")
        );

        assert!(
            Filter::parse(b"ItemDisplay[rin]: %DGREEN%%NAME%")
                .unwrap_err()
                .contains("unsupported action %DGREEN%")
        );
    }
}
