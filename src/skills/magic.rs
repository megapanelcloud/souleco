//! Magic (mana and the like). No timer: the amount is written down with its time when something
//! changes it, and what came back since is added when someone asks.

use std::cell::Cell;
use std::sync::Arc;
use std::time::Instant;

use soulshale_plugin::Uuid;

use crate::core::expr::{Num, Var, Vars};
use crate::core::util::lock;
use crate::engine::{Engine, Purse};
use crate::skills::Skills;
use crate::skills::config::{Config, Magic};
use crate::skills::data::{Pool, Values, at};
use crate::skills::store::{PlayerData, State};

/// An expression about a player, not about an event.
struct Of<'a> {
    engine: &'a Engine,
    player: Uuid,
}

impl Vars for Of<'_> {
    fn var(&self, _var: Var) -> f64 {
        0.0
    }
    fn placeholder(&self, name: &str) -> f64 {
        self.engine.placeholder(self.player, name)
    }
}

thread_local! {
    /// How many expressions of magic types wait for each other.
    static DEPTH: Cell<u8> = const { Cell::new(0) };
}

/// Evaluates an expression whose placeholders may lead to other magic types. A type that depends
/// on itself gives 0 instead of never ending.
fn eval(engine: &Engine, player: Uuid, num: &Num) -> f64 {
    if let Some(value) = num.constant() {
        return value;
    }
    DEPTH.with(|depth| {
        if depth.get() >= 4 {
            return 0.0;
        }
        depth.set(depth.get() + 1);
        let value = num.eval(&Of { engine, player });
        depth.set(depth.get() - 1);
        value
    })
}

/// The amount now.
fn grown(pool: Option<&Pool>, full: bool, limit: f64, rate: f64, now: Instant) -> f64 {
    match pool {
        Some(p) => {
            let seconds = now.saturating_duration_since(p.at).as_secs_f64();
            (p.amount + seconds * rate).clamp(0.0, limit)
        }
        None if full => limit,
        None => 0.0,
    }
}

impl Skills {
    /// The most of a magic type a player can have.
    #[must_use]
    pub fn magic_limit(&self, player: Uuid, magic: &Magic) -> f64 {
        eval(&self.engine, player, &magic.limit).max(0.0)
    }

    fn magic_rate(&self, player: Uuid, magic: &Magic) -> f64 {
        eval(&self.engine, player, &magic.rate).max(0.0)
    }

    /// How much of a magic type a player has.
    #[must_use]
    pub fn magic(&self, data: &PlayerData, magic: &Magic) -> f64 {
        let (limit, rate) = (self.magic_limit(data.uuid, magic), self.magic_rate(data.uuid, magic));
        data.values(|v| {
            let rate = rate * regen(v, magic.slot);
            grown(v.magic.get(magic.slot), magic.full, limit, rate, Instant::now())
        })
        .unwrap_or(0.0)
    }

    /// Changes how much of a magic type a player has. `f` gets the amount and answers the new
    /// one, or `None` to leave it. Returns whether it changed.
    pub fn change_magic(
        &self,
        config: &Config,
        data: &PlayerData,
        magic: &Magic,
        f: impl FnOnce(f64) -> Option<f64>,
    ) -> bool {
        let (limit, rate) = (self.magic_limit(data.uuid, magic), self.magic_rate(data.uuid, magic));
        let mut kept = lock(&data.kept);
        if kept.state != State::Ready {
            return false;
        }
        let values = &mut kept.values;
        let now = Instant::now();
        let rate = rate * regen(values, magic.slot);
        let Some(amount) = f(grown(values.magic.get(magic.slot), magic.full, limit, rate, now)) else {
            return false;
        };
        // The slots before it that nothing changed yet stay what players join with.
        let new = Pool { amount: amount.clamp(0.0, limit), at: now };
        match values.magic.get_mut(magic.slot) {
            Some(pool) => *pool = new,
            None => {
                for slot in values.magic.len()..magic.slot {
                    let full = config.magic(slot).is_some_and(|m| m.full);
                    values.magic.push(Pool { amount: if full { f64::INFINITY } else { 0.0 }, at: now });
                }
                values.magic.push(new);
            }
        }
        true
    }

    /// Starts the clock of magic that players do not join with, so that it grows from now on.
    pub fn start_magic(&self, data: &PlayerData, config: &Config) {
        for magic in config.magics().filter(|m| !m.full) {
            if data.values(|v| v.magic.get(magic.slot).is_none()) == Some(true) {
                self.change_magic(config, data, magic, Some);
            }
        }
    }
}

fn regen(values: &Values, slot: usize) -> f64 {
    values.regen.get(slot).map_or(1.0, |r| f64::from(*r))
}

/// Notes by how much a magic type comes back faster.
#[allow(clippy::cast_possible_truncation, reason = "a multiplier")]
pub fn set_regen(values: &mut Values, slot: usize, multiplier: f64) {
    if let Some(entry) = at(&mut values.regen, slot, 1.0) {
        *entry = multiplier.clamp(0.0, 1e6) as f32;
    }
}

/// Lets effects cost magic: `mana_cost: 10`.
pub struct Costs(pub Arc<Skills>);

impl Purse for Costs {
    fn pay(&self, player: Uuid, currency: u32, amount: f64, only_ask: bool) -> bool {
        let config = self.0.config();
        let Some(magic) = config.magics().find(|m| m.name_id == currency) else {
            return false;
        };
        let Some(data) = self.0.store.get(player) else {
            return false;
        };
        if only_ask {
            return self.0.magic(&data, magic) >= amount;
        }
        self.0.change_magic(&config, &data, magic, |have| (have >= amount).then_some(have - amount))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn grows_with_time() {
        let now = Instant::now();
        let later = now + Duration::from_secs(10);
        let pool = Pool { amount: 20.0, at: now };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} {b}");
        near(grown(Some(&pool), true, 100.0, 2.0, later), 40.0);
        near(grown(Some(&pool), true, 30.0, 2.0, later), 30.0);
        near(grown(None, true, 100.0, 2.0, later), 100.0);
        near(grown(None, false, 100.0, 2.0, later), 0.0);
        near(grown(Some(&Pool { amount: f64::INFINITY, at: now }), true, 90.0, 0.0, later), 90.0);
        // The clock never runs backwards.
        near(grown(Some(&pool), true, 100.0, 2.0, now.checked_sub(Duration::from_secs(5)).unwrap()), 20.0);
    }
}
