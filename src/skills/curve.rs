//! How much experience a level needs, and what levels give.

use crate::core::expr::Num;
use crate::core::yaml::Node;

/// No skill gets higher, so a formula without a maximum cannot run away.
pub const MOST_LEVELS: u32 = 1_000_000;
/// The most levels one gain gives at once. The rest of the experience counts at the next gain.
const MOST_AT_ONCE: u32 = 1000;
/// More experience than this is not kept.
pub const MOST_XP: f64 = 1e15;

/// What each level of a skill costs. Every skill starts at level 0.
#[derive(Clone, Debug, PartialEq)]
pub enum Curve {
    /// The cost of reaching level 1, 2, 3, ...
    List(Box<[f64]>),
    /// An expression of the level a player has (1 at level 0) and the last level.
    Formula(Num, u32),
}

impl Curve {
    /// Reads `xp-formula` with `max-level`, or `xp-requirements`.
    pub fn parse(node: &Node) -> Result<Curve, String> {
        if let Some(formula) = node.get("xp-formula").text() {
            let most = node
                .get("max-level")
                .as_i64()
                .map_or(MOST_LEVELS, |m| u32::try_from(m).unwrap_or(0).min(MOST_LEVELS));
            return Ok(Curve::Formula(Num::parse(&formula)?, most));
        }
        let list = node.get("xp-requirements").list();
        if list.is_empty() {
            return Err("`xp-requirements` or `xp-formula` is missing".to_owned());
        }
        let costs: Option<Box<[f64]>> = list.iter().map(|n| n.as_f64().filter(|v| *v > 0.0)).collect();
        costs.map(Curve::List).ok_or_else(|| "`xp-requirements` may only have numbers above 0".to_owned())
    }

    /// The last level.
    #[must_use]
    pub fn most(&self) -> u32 {
        match self {
            Curve::List(costs) => u32::try_from(costs.len()).unwrap_or(MOST_LEVELS),
            Curve::Formula(_, most) => *most,
        }
    }

    /// What the next level costs at a level; `None` at the last one.
    #[must_use]
    pub fn next(&self, level: u32) -> Option<f64> {
        if level >= self.most() {
            return None;
        }
        let cost = match self {
            Curve::List(costs) => *costs.get(level as usize)?,
            Curve::Formula(formula, _) => formula.at_level(f64::from(level.max(1))),
        };
        (cost > 0.0).then_some(cost)
    }

    /// Adds experience; returns the new level and what is left towards the next.
    #[must_use]
    pub fn add(&self, mut level: u32, xp: f64, gained: f64) -> (u32, f64) {
        let mut xp = (xp + gained).clamp(0.0, MOST_XP);
        for _ in 0..MOST_AT_ONCE {
            match self.next(level) {
                Some(cost) if xp >= cost => {
                    xp -= cost;
                    level += 1;
                }
                _ => break,
            }
        }
        (level, xp)
    }

    /// The part of the next level that is done, 0 to 1. 1 at the last level.
    #[must_use]
    pub fn progress(&self, level: u32, xp: f64) -> f64 {
        self.next(level).map_or(1.0, |cost| (xp / cost).clamp(0.0, 1.0))
    }
}

/// Levels of a stat or an effect that a skill gives.
#[derive(Clone, Debug, PartialEq)]
pub struct Reward {
    /// The slot of the stat or effect.
    pub slot: usize,
    /// How many levels each time.
    pub levels: i32,
    start: Option<u32>,
    end: Option<u32>,
    every: u32,
    only: Option<Box<[u32]>>,
}

impl Reward {
    /// Reads an entry of `rewards` for the stat or effect in a slot.
    #[must_use]
    pub fn parse(node: &Node, slot: usize) -> Reward {
        let level = |key: &str| node.get(key).as_i64().and_then(|v| u32::try_from(v).ok());
        let only = node.has("level-list").then(|| {
            let mut all: Vec<u32> = node
                .get("level-list")
                .list()
                .iter()
                .filter_map(|n| n.as_i64().and_then(|v| u32::try_from(v).ok()))
                .collect();
            all.sort_unstable();
            all.dedup();
            all.into()
        });
        Reward {
            slot,
            levels: node.get("levels").as_i64().and_then(|v| i32::try_from(v).ok()).unwrap_or(1),
            start: level("start-level"),
            end: level("end-level"),
            every: level("every").unwrap_or(1).max(1),
            only,
        }
    }

    /// How many of the levels 1 to `level` give it.
    fn times(&self, level: u32) -> u32 {
        // With an end, `every: 2` counts from the start (its second level is the first to give);
        // without one, the start itself gives.
        let zero = match self.end {
            Some(_) => self.start.unwrap_or(1).saturating_sub(1),
            None => self.start.unwrap_or(0),
        };
        let first = self.start.unwrap_or(1).max(1);
        let last = level.min(self.end.unwrap_or(u32::MAX));
        if let Some(only) = &self.only {
            let gives = |l: &&u32| (first..=last).contains(*l) && (**l).abs_diff(zero) % self.every == 0;
            return u32::try_from(only.iter().filter(gives).count()).unwrap_or(0);
        }
        // Multiples of `every` counted from `zero`, without those before the first level.
        let upto = |l: u32| l.checked_sub(zero).map_or(0, |d| d / self.every + 1);
        upto(last).saturating_sub(upto(first.saturating_sub(1)))
    }

    /// The levels it gives in total at a skill level.
    #[must_use]
    pub fn total(&self, level: u32) -> i32 {
        i32::try_from(self.times(level)).unwrap_or(i32::MAX).saturating_mul(self.levels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(yaml: &str) -> Curve {
        Curve::parse(&Node::parse(yaml).unwrap()).unwrap()
    }

    fn totals(yaml: &str, upto: u32) -> Vec<i32> {
        let reward = Reward::parse(&Node::parse(yaml).unwrap(), 0);
        (0..=upto).map(|l| reward.total(l)).collect()
    }

    /// The rule as it is written down, one level after the other.
    fn slowly(start: Option<u32>, end: Option<u32>, every: u32, level: u32) -> i32 {
        let gives = |l: u32| {
            if start.is_some_and(|s| l < s) || end.is_some_and(|e| l > e) {
                return false;
            }
            match end {
                Some(_) => (l + 1 - start.unwrap_or(1)).is_multiple_of(every),
                None => (l - start.unwrap_or(0)).is_multiple_of(every),
            }
        };
        i32::try_from((1..=level).filter(|l| gives(*l)).count()).unwrap()
    }

    #[test]
    fn lists() {
        let c = curve("xp-requirements: [50, 125, 200]");
        assert_eq!((c.most(), c.next(0), c.next(2), c.next(3)), (3, Some(50.0), Some(200.0), None));
        assert_eq!(c.add(0, 0.0, 49.5), (0, 49.5));
        assert_eq!(c.add(0, 49.5, 0.5), (1, 0.0));
        assert_eq!(c.add(0, 0.0, 180.0), (2, 5.0));
        // What is too much stays at the last level.
        assert_eq!(c.add(2, 0.0, 1000.0), (3, 800.0));
        assert!((c.progress(1, 62.5) - 0.5).abs() < 1e-9);
        assert!((c.progress(3, 0.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn formulas() {
        let c = curve("xp-formula: (2 ^ %level%) * 25\nmax-level: 3");
        // Levels 1 and 2 cost the same: the formula sees the level reached so far, at least 1.
        assert_eq!((c.next(0), c.next(1), c.next(2)), (Some(50.0), Some(50.0), Some(100.0)));
        assert_eq!(c.next(3), None);
        // One that never costs anything stops instead of giving endless levels.
        let free = curve("xp-formula: 0 * %level%");
        assert_eq!(free.add(0, 0.0, 10.0), (0, 10.0));
        let cheap = curve("xp-formula: '0.001'");
        assert_eq!(cheap.add(0, 0.0, 1e9).0, MOST_AT_ONCE);
        assert!(Curve::parse(&Node::parse("a: 1").unwrap()).is_err());
        assert!(Curve::parse(&Node::parse("xp-requirements: [5, x]").unwrap()).is_err());
    }

    #[test]
    fn rewards() {
        assert_eq!(totals("levels: 2", 3), [0, 2, 4, 6]);
        assert_eq!(totals("levels: 1\nstart-level: 3", 5), [0, 0, 0, 1, 2, 3]);
        assert_eq!(totals("levels: 1\nend-level: 2", 4), [0, 1, 2, 2, 2]);
        assert_eq!(totals("levels: 1\nlevel-list: [4, 2, 2]", 5), [0, 0, 1, 1, 2, 2]);
        for start in [None, Some(1), Some(2), Some(5)] {
            for end in [None, Some(3), Some(9)] {
                for every in 1..4 {
                    let reward = Reward { slot: 0, levels: 1, start, end, every, only: None };
                    for level in 0..20 {
                        let want = slowly(start, end, every, level);
                        assert_eq!(reward.total(level), want, "{start:?} {end:?} {every} {level}");
                    }
                }
            }
        }
    }
}
