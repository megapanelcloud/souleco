//! Number expressions of the configuration, e.g. `1 + 0.2 * %level%`.
//!
//! An expression is compiled once when a configuration is loaded, into a short list of stack
//! operations; an expression without variables becomes one number. Evaluating allocates nothing.
//!
//! Operators, loosest first: `||`, `&&`, comparisons (`<`, `<=`, `>`, `>=`, `==` or `=`, `!=`; 1 for
//! true, 0 for false), `+ -`, `* / %`, unary `-`, `^`. Functions: `min`, `max`, `ceil`,
//! `floor`, `round`, `abs`, `sqrt`, `pow`, `random(a, b)`.

use std::sync::Arc;

use crate::core::util;

mod parse;

use parse::Parser;

/// A value the engine knows while an effect runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Var {
    /// `%level%`: the level of the enchantment, talisman, skill or item.
    Level,
    /// `%v%` / `%value%`: the number of the trigger (damage, experience, distance, ...).
    Value,
    /// `%victim_health%`.
    VictimHealth,
    /// `%victim_max_health%`.
    VictimMaxHealth,
    /// `%victim_level%`: the experience level of a player victim, else 0.
    VictimLevel,
    /// `%player_health%`.
    PlayerHealth,
    /// `%player_max_health%`.
    PlayerMaxHealth,
    /// `%player_xp_level%`: the experience level.
    PlayerLevel,
    /// `%player_food%`.
    PlayerFood,
    /// `%distance%`: from the player to the victim.
    Distance,
}

const VARS: &[(&str, Var)] = &[
    ("level", Var::Level),
    ("v", Var::Value),
    ("value", Var::Value),
    ("victim_health", Var::VictimHealth),
    ("victim_max_health", Var::VictimMaxHealth),
    ("victim_level", Var::VictimLevel),
    ("player_health", Var::PlayerHealth),
    ("player_max_health", Var::PlayerMaxHealth),
    ("player_xp_level", Var::PlayerLevel),
    ("player_food", Var::PlayerFood),
    ("distance", Var::Distance),
];

/// The names between percent signs that look like a variable of the engine but are none: those
/// without the namespace of another plugin, or in one of the engine's own.
#[must_use]
pub fn doubtful_variables(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        rest = &rest[start + 1..];
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
        if end == 0 || !rest[end..].starts_with('%') {
            continue;
        }
        let name = &rest[..end];
        let lower = name.to_ascii_lowercase();
        let own = ["player_", "victim_", "trigger_"].iter().any(|ns| lower.starts_with(ns));
        if (own || !lower.contains('_')) && !VARS.iter().any(|(n, _)| *n == lower) {
            out.push(name);
        }
        rest = &rest[end + 1..];
    }
    out
}

/// Answers the variables of an expression.
pub trait Vars {
    /// The value of an engine variable.
    fn var(&self, var: Var) -> f64;
    /// The value of another placeholder, by its name without the percent signs; 0 if unknown.
    fn placeholder(&self, name: &str) -> f64;
}

/// [`Vars`] with a level only, for descriptions and prices.
#[derive(Clone, Copy, Debug)]
pub struct Level(pub f64);

impl Vars for Level {
    fn var(&self, var: Var) -> f64 {
        if var == Var::Level { self.0 } else { 0.0 }
    }
    fn placeholder(&self, _name: &str) -> f64 {
        0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
    Min,
    Max,
    Random,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Un {
    Neg,
    Ceil,
    Floor,
    Round,
    Abs,
    Sqrt,
}

#[derive(Clone, Debug, PartialEq)]
enum Op {
    Num(f64),
    Var(Var),
    Placeholder(Arc<str>),
    Bin(Bin),
    Un(Un),
}

const MAX_STACK: usize = 16;

/// A compiled expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Num {
    /// A fixed number.
    Const(f64),
    /// A number that depends on variables.
    Expr(Box<[Op_]>),
}

/// One operation of a compiled expression (opaque).
#[derive(Clone, Debug, PartialEq)]
pub struct Op_(Op);

impl Default for Num {
    fn default() -> Num {
        Num::Const(0.0)
    }
}

fn truth(v: bool) -> f64 {
    f64::from(u8::from(v))
}

#[allow(clippy::float_cmp, reason = "configured comparisons are exact by design")]
fn binary(op: Bin, a: f64, b: f64) -> f64 {
    match op {
        Bin::Add => a + b,
        Bin::Sub => a - b,
        Bin::Mul => a * b,
        // Dividing by zero gives 0 instead of infinity, which no game value survives.
        Bin::Div => {
            if b == 0.0 {
                0.0
            } else {
                a / b
            }
        }
        Bin::Rem => {
            if b == 0.0 {
                0.0
            } else {
                a % b
            }
        }
        Bin::Pow => a.powf(b),
        Bin::Lt => truth(a < b),
        Bin::Le => truth(a <= b),
        Bin::Gt => truth(a > b),
        Bin::Ge => truth(a >= b),
        Bin::Eq => truth(a == b),
        Bin::Ne => truth(a != b),
        Bin::And => truth(a != 0.0 && b != 0.0),
        Bin::Or => truth(a != 0.0 || b != 0.0),
        Bin::Min => a.min(b),
        Bin::Max => a.max(b),
        Bin::Random => a + util::random() * (b - a),
    }
}

fn unary(op: Un, a: f64) -> f64 {
    match op {
        Un::Neg => -a,
        Un::Ceil => a.ceil(),
        Un::Floor => a.floor(),
        Un::Round => a.round(),
        Un::Abs => a.abs(),
        Un::Sqrt => a.max(0.0).sqrt(),
    }
}

impl Num {
    /// Compiles an expression.
    pub fn parse(text: &str) -> Result<Num, String> {
        let mut parser = Parser { rest: text.trim(), ops: Vec::new(), depth: 0 };
        parser.expression(0)?;
        parser.space();
        if !parser.rest.is_empty() {
            return Err(format!("unexpected `{}` in `{text}`", parser.rest));
        }
        let ops = parser.ops;
        let (mut depth, mut max) = (0usize, 0usize);
        for op in &ops {
            match op {
                Op::Bin(_) => depth -= 1,
                Op::Un(_) => {}
                _ => depth += 1,
            }
            max = max.max(depth);
        }
        if max > MAX_STACK {
            return Err(format!("`{text}` is nested too deeply"));
        }
        let fixed =
            ops.iter().all(|op| !matches!(op, Op::Var(_) | Op::Placeholder(_) | Op::Bin(Bin::Random)));
        let num = Num::Expr(ops.into_iter().map(Op_).collect());
        Ok(if fixed { Num::Const(num.eval(&Level(0.0))) } else { num })
    }

    /// The fixed value, if the expression has no variables.
    #[must_use]
    pub fn constant(&self) -> Option<f64> {
        match self {
            Num::Const(v) => Some(*v),
            Num::Expr(_) => None,
        }
    }

    /// Whether the value depends on more than the level, so it can change while the holder stays
    /// the same.
    #[must_use]
    pub fn is_dynamic(&self) -> bool {
        match self {
            Num::Const(_) => false,
            Num::Expr(ops) => ops.iter().any(|op| {
                matches!(&op.0, Op::Placeholder(_) | Op::Bin(Bin::Random))
                    || matches!(&op.0, Op::Var(v) if *v != Var::Level)
            }),
        }
    }

    /// The value now; never infinite or NaN.
    pub fn eval<V: Vars + ?Sized>(&self, vars: &V) -> f64 {
        let ops = match self {
            Num::Const(v) => return *v,
            Num::Expr(ops) => ops,
        };
        let mut stack = [0f64; MAX_STACK];
        let mut top = 0usize;
        for op in ops {
            match &op.0 {
                Op::Num(v) => {
                    stack[top] = *v;
                    top += 1;
                }
                Op::Var(v) => {
                    stack[top] = vars.var(*v);
                    top += 1;
                }
                Op::Placeholder(name) => {
                    stack[top] = vars.placeholder(name);
                    top += 1;
                }
                Op::Bin(b) => {
                    top -= 1;
                    stack[top - 1] = binary(*b, stack[top - 1], stack[top]);
                }
                Op::Un(u) => stack[top - 1] = unary(*u, stack[top - 1]),
            }
        }
        if stack[0].is_finite() { stack[0] } else { 0.0 }
    }

    /// The value for a level, for descriptions.
    #[must_use]
    pub fn at_level(&self, level: f64) -> f64 {
        self.eval(&Level(level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_unknown_variables_from_those_of_other_plugins() {
        let text = "(%level% * 8) % 100 + %nope% + %player_nope% + %ecoskills_mining% % 3 + %Victim_Level%";
        assert_eq!(doubtful_variables(text), ["nope", "player_nope"]);
    }

    fn at(text: &str, level: f64) -> f64 {
        Num::parse(text).unwrap().at_level(level)
    }

    #[test]
    fn reads_the_upstream_expressions() {
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} != {b}");
        close(at("1 + 0.2 * %level%", 3.0), 1.6);
        close(at("(%level% * 8) % 100", 15.0), 20.0);
        close(at("(18 % %level% * 2) / 20", 5.0), 0.3);
        close(at("floor(%level% * 8 / 100) + 2", 20.0), 3.0);
        close(at("min(%level% * 3, 100)", 50.0), 100.0);
        close(at("max(1, 2, %level%)", 7.0), 7.0);
        close(at("1 - (%level% * 0.0025)", 40.0), 0.9);
        close(at("-2^2", 0.0), -4.0);
        close(at("2^3^2", 0.0), 512.0);
        close(at("10 - 4 - 3", 0.0), 3.0);
        close(at("-%level% + 10", 4.0), 6.0);
        close(at("%level% >= 3 && %level% < 5", 4.0), 1.0);
        close(at("5 / 0", 0.0), 0.0);
        // `require: "%level% = 20"`
        close(at("%level% = 20", 20.0), 1.0);
        close(at("%level% = 20 || %level% >= 50", 21.0), 0.0);
    }

    #[test]
    fn folds_and_classifies() {
        assert_eq!(Num::parse("2 * (3 + 4)").unwrap(), Num::Const(14.0));
        assert!(!Num::parse("%level% * 2").unwrap().is_dynamic());
        assert!(Num::parse("%player_health%").unwrap().is_dynamic());
        assert!(Num::parse("1 + %ecoskills_crit_damage%").unwrap().is_dynamic());
        assert!(Num::parse("random(1, 2)").unwrap().constant().is_none());
    }

    #[test]
    fn refuses_broken_expressions() {
        for bad in ["", "1 +", "(1", "foo", "foo(1)", "%level", "1 2", "min(1", "% %", "1..2"] {
            assert!(Num::parse(bad).is_err(), "{bad}");
        }
        let deep = format!("{}1{}", "1+(".repeat(40), ")".repeat(40));
        assert!(Num::parse(&deep).is_err());
        let hostile = "(".repeat(100_000);
        assert!(Num::parse(&hostile).is_err());
    }
}
