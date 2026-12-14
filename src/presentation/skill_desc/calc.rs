//! The skills.txt / skilldesc.txt / missiles.txt formula language (parser and integer evaluator).
//!
//! - Formula codes follow installed `skillcalc.txt` row order (`ln12` = 0 through `m3xm` = 126).
//!   `super::Eval` resolves skill and missile values for the integer evaluator.
//! - Reference forms: `skill('Name'.code)` (the code on that skill at its total level), `miss('name'.code)` (a
//!   missile code at the current skill level), `sklvl('Name'.a.b)` (code b on that skill at the level that code a
//!   gives on the current skill) and `stat('name'.accr)` (a character stat).
//! - Functions `min(a,b)`, `max(a,b)`; `rand(a,b)` is random and evaluates UNRESOLVED (a tooltip line using it is
//!   left out).
//! - Operators: `?:`, comparisons `< > <= >= == !=` (1 or 0), `+ -`, `* /` (C truncating division; a division by
//!   zero gives 0, HYPOTHESIS), unary minus. Precedence follows C (HYPOTHESIS for the game's own parser; no
//!   installed formula depends on a non-C order).

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Expr {
    Num(i64),
    Code(String),
    /// `skill('Name'.code)`
    Skill(String, String),
    /// `miss('name'.code)`
    Missile(String, String),
    /// `sklvl('Name'.level_code.code)`
    SkillAt(String, String, String),
    /// `stat('name'.accr)`
    Stat(String, String),
    Call(String, Vec<Expr>),
    Neg(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
}

impl Op {
    pub(crate) fn apply(self, a: i64, b: i64) -> i64 {
        // The game's evaluator works on 32-bit ints; wrap the same way.
        let (a, b) = (a as i32, b as i32);
        i64::from(match self {
            Op::Add => a.wrapping_add(b),
            Op::Sub => a.wrapping_sub(b),
            Op::Mul => a.wrapping_mul(b),
            Op::Div => if b == 0 { 0 } else { a.wrapping_div(b) },
            Op::Lt => i32::from(a < b),
            Op::Gt => i32::from(a > b),
            Op::Le => i32::from(a <= b),
            Op::Ge => i32::from(a >= b),
            Op::Eq => i32::from(a == b),
            Op::Ne => i32::from(a != b),
        })
    }
}

/// Parse one formula cell; None for an empty cell or text that is not a formula.
pub(crate) fn parse(text: &str) -> Option<Expr> {
    let text = text.trim().trim_matches('"');
    if text.is_empty() {
        return None;
    }
    let mut p = Parser { s: text.as_bytes(), i: 0 };
    let e = p.cond()?;
    p.ws();
    (p.i == p.s.len()).then_some(e)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, tok: &str) -> bool {
        self.ws();
        if self.s[self.i..].starts_with(tok.as_bytes()) {
            self.i += tok.len();
            true
        } else {
            false
        }
    }

    fn cond(&mut self) -> Option<Expr> {
        let c = self.cmp()?;
        if self.eat("?") {
            let a = self.cond()?;
            if !self.eat(":") {
                return None;
            }
            let b = self.cond()?;
            return Some(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)));
        }
        Some(c)
    }

    fn cmp(&mut self) -> Option<Expr> {
        let mut l = self.add()?;
        loop {
            let op = if self.eat("<=") {
                Op::Le
            } else if self.eat(">=") {
                Op::Ge
            } else if self.eat("==") {
                Op::Eq
            } else if self.eat("!=") {
                Op::Ne
            } else if self.eat("<") {
                Op::Lt
            } else if self.eat(">") {
                Op::Gt
            } else {
                return Some(l);
            };
            let r = self.add()?;
            l = Expr::Bin(op, Box::new(l), Box::new(r));
        }
    }

    fn add(&mut self) -> Option<Expr> {
        let mut l = self.mul()?;
        loop {
            let op = match self.peek() {
                Some(b'+') => Op::Add,
                Some(b'-') => Op::Sub,
                _ => return Some(l),
            };
            self.i += 1;
            let r = self.mul()?;
            l = Expr::Bin(op, Box::new(l), Box::new(r));
        }
    }

    fn mul(&mut self) -> Option<Expr> {
        let mut l = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(b'*') => Op::Mul,
                Some(b'/') => Op::Div,
                _ => return Some(l),
            };
            self.i += 1;
            let r = self.unary()?;
            l = Expr::Bin(op, Box::new(l), Box::new(r));
        }
    }

    fn unary(&mut self) -> Option<Expr> {
        match self.peek()? {
            b'-' => {
                self.i += 1;
                Some(Expr::Neg(Box::new(self.unary()?)))
            }
            b'+' => {
                self.i += 1;
                self.unary()
            }
            b'(' => {
                self.i += 1;
                let e = self.cond()?;
                self.eat(")").then_some(e)
            }
            b'0'..=b'9' => {
                let start = self.i;
                while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok().map(Expr::Num)
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let name = self.ident();
                if !self.eat("(") {
                    return Some(Expr::Code(name));
                }
                if self.peek() == Some(b'\'') {
                    self.i += 1;
                    let start = self.i;
                    while self.i < self.s.len() && self.s[self.i] != b'\'' {
                        self.i += 1;
                    }
                    let target = String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
                    self.i += 1;
                    let mut codes = Vec::new();
                    while self.eat(".") {
                        self.ws();
                        codes.push(self.ident());
                    }
                    if !self.eat(")") {
                        return None;
                    }
                    let lower = name.to_ascii_lowercase();
                    return match (lower.as_str(), codes.as_slice()) {
                        ("skill" | "sksrc", [c]) => Some(Expr::Skill(target, c.clone())),
                        ("miss", [c]) => Some(Expr::Missile(target, c.clone())),
                        ("sklvl", [a, b]) => Some(Expr::SkillAt(target, a.clone(), b.clone())),
                        ("stat", [c]) => Some(Expr::Stat(target, c.clone())),
                        _ => None,
                    };
                }
                let mut args = Vec::new();
                if !self.eat(")") {
                    loop {
                        args.push(self.cond()?);
                        if self.eat(")") {
                            break;
                        }
                        if !self.eat(",") {
                            return None;
                        }
                    }
                }
                Some(Expr::Call(name.to_ascii_lowercase(), args))
            }
            _ => None,
        }
    }

    fn ident(&mut self) -> String {
        let start = self.i;
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.s[start..self.i]).to_ascii_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(e: &Expr) -> i64 {
        match e {
            Expr::Num(n) => *n,
            Expr::Neg(e) => -num(e),
            Expr::Bin(op, a, b) => op.apply(num(a), num(b)),
            Expr::Cond(c, a, b) => if num(c) != 0 { num(a) } else { num(b) },
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn arithmetic_is_c_integer_math() {
        for (text, value) in [
            ("45", 45), ("1+2*3", 7), ("(1+2)*3", 9), ("7/2", 3), ("-7/2", -3), ("5/0", 0),
            ("3>2?10:20", 10), ("1<0?10:20", 20), ("2>=2", 1), ("10-2-3", 5), ("100/10/5", 2),
        ] {
            assert_eq!(num(&parse(text).unwrap()), value, "{text}");
        }
    }

    #[test]
    fn references_parse() {
        assert_eq!(parse("miss('blizzardcenter'.rang)"), Some(Expr::Missile("blizzardcenter".into(), "rang".into())));
        assert_eq!(parse("skill('Ice Bolt'.blvl)*par8"), Some(Expr::Bin(
            Op::Mul,
            Box::new(Expr::Skill("Ice Bolt".into(), "blvl".into())),
            Box::new(Expr::Code("par8".into())),
        )));
        assert_eq!(parse("sklvl('Holy Fire'.ln56.edmn)"), Some(Expr::SkillAt("Holy Fire".into(), "ln56".into(), "edmn".into())));
        assert_eq!(parse("sksrc('Enhanced Entropy'.lvl)"), Some(Expr::Skill("Enhanced Entropy".into(), "lvl".into())));
        assert_eq!(parse("min(ln12,24)"), Some(Expr::Call("min".into(), vec![Expr::Code("ln12".into()), Expr::Num(24)])));
        assert_eq!(parse(""), None);
        assert_eq!(parse("1+"), None);
    }
}
