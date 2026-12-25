//! What effects do to drops, as steps that can run again: once on the drops an event names, for
//! the effects that look at them, and once on what really came into the world.

use std::sync::Arc;

use soulshale_plugin::prelude::*;

use crate::core::lookup::ItemTest;
use crate::engine::Engine;

/// The most items one multiplied stack turns into.
const MOST: u32 = 6400;
/// The size of the stacks a multiplied one is cut into.
const STACK: u32 = 64;

/// One change an effect makes to the drops.
pub enum DropOp {
    /// Smelts what a furnace would.
    Smelt {
        /// Whether smelting gives experience.
        xp: bool,
    },
    /// Multiplies the amounts.
    Multiply {
        /// The multiplier with the fortune bonus in it.
        factor: f64,
        /// From 0 to 1: rounds the fraction of an amount the same way every time.
        draw: f64,
        /// Which items; empty for all.
        only: Arc<ItemTest>,
    },
    /// One more stack.
    Add(ItemStack),
}

/// How many items a stack of `count` becomes.
pub fn multiplied(count: u32, factor: f64, draw: f64) -> u32 {
    let total = (f64::from(count) * factor + draw).floor();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped")]
    let total = total.clamp(0.0, f64::from(MOST)) as u32;
    total
}

impl DropOp {
    /// Changes the drops; new stacks go to the end. Returns whether anything changed and the
    /// experience it gives.
    pub fn apply(&self, engine: &Engine, drops: &mut Vec<ItemStack>) -> Result<(bool, f64)> {
        match self {
            DropOp::Smelt { xp } => smelt(engine, drops, *xp),
            DropOp::Multiply { factor, draw, only } => {
                let mut changed = false;
                let mut extra = Vec::new();
                for stack in drops.iter() {
                    if stack.is_empty() || !(only.is_empty() || only.matches(stack.handle())) {
                        continue;
                    }
                    let count = stack.count()?;
                    let total = multiplied(count, *factor, *draw);
                    changed |= total != count;
                    stack.set_count(total.min(STACK))?;
                    let mut left = total.saturating_sub(STACK);
                    while left > 0 {
                        let more = stack.try_clone()?;
                        more.set_count(left.min(STACK))?;
                        left = left.saturating_sub(STACK);
                        extra.push(more);
                    }
                }
                drops.append(&mut extra);
                Ok((changed, 0.0))
            }
            DropOp::Add(stack) => {
                drops.push(stack.try_clone()?);
                Ok((true, 0.0))
            }
        }
    }
}

fn smelt(engine: &Engine, drops: &mut [ItemStack], gives_xp: bool) -> Result<(bool, f64)> {
    let (mut changed, mut xp) = (false, 0.0);
    for stack in drops {
        if stack.is_empty() {
            continue;
        }
        let Some(smelted) = engine.smelted(stack.kind()?) else {
            continue;
        };
        let count = stack.count()?;
        *stack = ItemStack::new(smelted.item, count * smelted.count.max(1))?;
        if gives_xp {
            xp += f64::from(smelted.xp) * f64::from(count);
        }
        changed = true;
    }
    Ok((changed, xp))
}

#[cfg(test)]
mod tests {
    use super::multiplied;

    #[test]
    fn amounts_round_by_the_draw_and_stay_bounded() {
        assert_eq!((multiplied(3, 2.0, 0.99), multiplied(3, 1.0, 0.0)), (6, 3));
        assert_eq!((multiplied(1, 1.5, 0.49), multiplied(1, 1.5, 0.5)), (1, 2));
        assert_eq!((multiplied(1, 0.0, 0.99), multiplied(64, 1e9, 0.0)), (0, 6400));
    }
}
