//! The parser.

use super::*;

pub(super) struct Parser<'a> {
    pub(super) rest: &'a str,
    pub(super) ops: Vec<Op>,
    /// Open recursion, bounded so no text can overflow the stack.
    pub(super) depth: usize,
}

impl Parser<'_> {
    pub(super) fn space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    pub(super) fn eat(&mut self, token: &str) -> bool {
        self.space();
        if let Some(rest) = self.rest.strip_prefix(token) {
            self.rest = rest;
            return true;
        }
        false
    }

    pub(super) fn operator(&mut self, min: u8) -> Option<(Bin, u8)> {
        // Longer tokens first.
        const TABLE: [(&str, Bin, u8); 15] = [
            ("||", Bin::Or, 1),
            ("&&", Bin::And, 2),
            ("<=", Bin::Le, 3),
            (">=", Bin::Ge, 3),
            ("==", Bin::Eq, 3),
            ("!=", Bin::Ne, 3),
            ("<", Bin::Lt, 3),
            (">", Bin::Gt, 3),
            ("=", Bin::Eq, 3),
            ("+", Bin::Add, 4),
            ("-", Bin::Sub, 4),
            ("*", Bin::Mul, 5),
            ("/", Bin::Div, 5),
            ("%", Bin::Rem, 5),
            ("^", Bin::Pow, 7),
        ];
        self.space();
        let (token, op, power) = TABLE.iter().find(|(t, ..)| self.rest.starts_with(t))?;
        if *power < min {
            return None;
        }
        self.rest = &self.rest[token.len()..];
        Some((*op, *power))
    }

    /// Precedence climbing: parses operators at least as tight as `min`.
    pub(super) fn expression(&mut self, min: u8) -> Result<(), String> {
        if self.ops.len() > 256 || self.depth > 64 {
            return Err("the expression is too long".to_owned());
        }
        self.depth += 1;
        self.atom()?;
        while let Some((op, power)) = self.operator(min) {
            // `^` groups to the right.
            self.expression(if op == Bin::Pow { power } else { power + 1 })?;
            self.ops.push(Op::Bin(op));
        }
        self.depth -= 1;
        Ok(())
    }

    pub(super) fn atom(&mut self) -> Result<(), String> {
        self.space();
        let Some(first) = self.rest.chars().next() else {
            return Err("the expression ends too early".to_owned());
        };
        match first {
            '-' => {
                self.rest = &self.rest[1..];
                self.expression(6)?;
                self.ops.push(Op::Un(Un::Neg));
            }
            '+' => {
                self.rest = &self.rest[1..];
                self.expression(6)?;
            }
            '(' => {
                self.rest = &self.rest[1..];
                self.expression(0)?;
                if !self.eat(")") {
                    return Err("a `)` is missing".to_owned());
                }
            }
            '%' => self.variable()?,
            '0'..='9' | '.' => {
                let end =
                    self.rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(self.rest.len());
                let (number, rest) = self.rest.split_at(end);
                let value = number.parse().map_err(|_| format!("`{number}` is no number"))?;
                self.ops.push(Op::Num(value));
                self.rest = rest;
            }
            c if c.is_ascii_alphabetic() => self.call()?,
            c => return Err(format!("unexpected `{c}`")),
        }
        Ok(())
    }

    pub(super) fn variable(&mut self) -> Result<(), String> {
        let body = &self.rest[1..];
        let Some(end) = body.find('%') else {
            return Err("a closing `%` is missing".to_owned());
        };
        let name = &body[..end];
        if name.is_empty() || name.contains(char::is_whitespace) {
            return Err(format!("`%{name}%` is no placeholder"));
        }
        self.ops.push(match VARS.iter().find(|(n, _)| *n == name) {
            Some((_, var)) => Op::Var(*var),
            None => Op::Placeholder(name.into()),
        });
        self.rest = &body[end + 1..];
        Ok(())
    }

    pub(super) fn call(&mut self) -> Result<(), String> {
        let end = self.rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(end);
        self.rest = rest;
        let name = name.to_ascii_lowercase();
        if name == "true" || name == "false" {
            self.ops.push(Op::Num(truth(name == "true")));
            return Ok(());
        }
        if !self.eat("(") {
            return Err(format!("`{name}` is no function call"));
        }
        let mut count = 0usize;
        let fold = match name.as_str() {
            "min" => Some(Bin::Min),
            "max" => Some(Bin::Max),
            _ => None,
        };
        loop {
            self.expression(0)?;
            count += 1;
            if count > 1
                && let Some(op) = fold
            {
                self.ops.push(Op::Bin(op));
            }
            if self.eat(",") {
                continue;
            }
            if self.eat(")") {
                break;
            }
            return Err(format!("a `)` is missing after `{name}(`"));
        }
        let op = match (name.as_str(), count) {
            ("min" | "max", _) => return Ok(()),
            ("ceil", 1) => Op::Un(Un::Ceil),
            ("floor", 1) => Op::Un(Un::Floor),
            ("round", 1) => Op::Un(Un::Round),
            ("abs", 1) => Op::Un(Un::Abs),
            ("sqrt", 1) => Op::Un(Un::Sqrt),
            ("pow", 2) => Op::Bin(Bin::Pow),
            ("random", 2) => Op::Bin(Bin::Random),
            _ => return Err(format!("unknown function `{name}` with {count} arguments")),
        };
        self.ops.push(op);
        Ok(())
    }
}
