//! Repairing items.

use soulshale_plugin::prelude::*;

use crate::core::lookup::lent;
use crate::core::{inv, util};
use crate::engine::Engine;
use crate::engine::effects::{after_event, run};
use crate::engine::trigger::{Slot, TriggerKind};

/// The slot of the only candidate that is the wanted item.
fn only_match<T: PartialEq>(wanted: &T, candidates: impl IntoIterator<Item = (Slot, T)>) -> Option<Slot> {
    let mut matches = candidates.into_iter().filter(|(_, item)| item == wanted).map(|(slot, _)| slot);
    matches.next().filter(|_| matches.next().is_none())
}

/// The item to repair: the one that provides the effect, else the one that takes damage, else the
/// held one. `None` when the damaged item cannot be told apart from another one worn or held.
fn repair_slot(ctx: &Ctx<'_>, player: Uuid, slot: Slot, damaged: Option<&str>) -> Result<Option<Slot>> {
    if slot != Slot::None {
        return Ok(Some(slot));
    }
    let Some(damaged) = damaged else {
        return Ok(Some(Slot::MainHand));
    };
    let mut worn = Vec::new();
    for slot in [Slot::MainHand, Slot::OffHand, Slot::Head, Slot::Chest, Slot::Legs, Slot::Feet] {
        let stack = inv::get(ctx, player, slot)?;
        if !stack.is_empty() {
            worn.push((slot, stack.to_snbt()?));
        }
    }
    Ok(only_match(&damaged, worn.iter().map(|(slot, item)| (*slot, item.as_str()))))
}

/// Takes wear off the item of a slot.
fn repair(ctx: &Ctx<'_>, player: Uuid, slot: Slot, damaged: Option<&str>, points: i64) -> Result<()> {
    let Some(slot) = repair_slot(ctx, player, slot, damaged)? else {
        return Ok(());
    };
    let stack = inv::get(ctx, player, slot)?;
    if stack.is_empty() {
        return Ok(());
    }
    let worn = stack.component("minecraft:damage").ok().and_then(|d| d.trim().parse::<i64>().ok());
    let Some(worn) = worn.filter(|w| *w > 0) else {
        return Ok(());
    };
    stack.set_component("minecraft:damage", &(worn - points).max(0).to_string())?;
    inv::set(ctx, player, slot, &stack)
}

/// Registers this group.
pub fn register(engine: &Engine) {
    // Repairs the item that provides the effect.
    engine.register_effect("repair_item", |args| {
        let damage = args.need_num("damage")?;
        run(move |t| {
            let mut left = damage.eval(t).max(0.0);
            let mut damaged = None;
            if t.data.kind == TriggerKind::DamageItem {
                let saved = left.min(t.out.amount);
                t.out.amount -= saved;
                left -= saved;
                if left < 1.0 {
                    return Ok(true);
                }
                damaged = t.item.map(|item| lent(item).to_snbt()).transpose()?;
            }
            let (player, slot, points) = (t.data.player, t.slot, util::round_random(left));
            // While an item takes damage, the inventory cannot be reached.
            after_event(t, player, 0, move |_, ctx| repair(ctx, player, slot, damaged.as_deref(), points))
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_only_an_item_that_can_be_told_apart() {
        let worn = [(Slot::MainHand, "sword"), (Slot::OffHand, "shield"), (Slot::Chest, "plate")];
        assert_eq!(only_match(&"plate", worn), Some(Slot::Chest));
        assert_eq!(only_match(&"bow", worn), None);
        assert_eq!(only_match(&"sword", [(Slot::MainHand, "sword"), (Slot::OffHand, "sword")]), None);
    }
}
