//! Items that stay with their player over a death.

use super::*;

/// The key under which items wait for their player to respawn.
pub(super) const KEPT: &str = "souleco:kept";

/// Takes the items out of a dying player's inventory that stay with them.
pub(super) fn keep_items(engine: &Arc<Engine>, ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
    let Some(set) = engine.player(player).map(|p| p.active()) else {
        return Ok(());
    };
    let mut slots = Vec::new();
    for (active, _) in set.passives(Passive::KeepItem) {
        match inv::number(ctx, player, active.slot) {
            Ok(Some(number)) => slots.push((number, active.slot)),
            Ok(None) => {}
            Err(e) => warn_not_kept(&active.slot, &e),
        }
    }
    let entity = ctx.entity(player);
    let mut kept: String = entity.get_data(KEPT)?.unwrap_or_default();
    let mut taken = Vec::new();
    for (_, slot) in once_each(slots) {
        match take(ctx, player, slot) {
            Ok(Some((stack, line))) => {
                kept.push_str(&line);
                taken.push((slot, stack));
            }
            Ok(None) => {}
            Err(e) => warn_not_kept(&slot, &e),
        }
    }
    if !taken.is_empty()
        && let Err(e) = entity.put_data(KEPT, kept)
    {
        // Better dropped than gone.
        for (slot, stack) in &taken {
            inv::set(ctx, player, *slot, stack)?;
        }
        return Err(e);
    }
    Ok(())
}

/// Each inventory slot once: the held one is named as the main hand and by its number.
fn once_each(mut slots: Vec<(u32, Slot)>) -> Vec<(u32, Slot)> {
    slots.sort_by_key(|(number, _)| *number);
    slots.dedup_by_key(|(number, _)| *number);
    slots
}

/// Empties a slot and returns what was in it, with the line it waits as.
fn take(ctx: &Ctx<'_>, player: Uuid, slot: Slot) -> Result<Option<(ItemStack, String)>> {
    let stack = inv::get(ctx, player, slot)?;
    if stack.is_empty() {
        return Ok(None);
    }
    let line = format!("{} {}\n", slot.name(), stack.to_snbt()?.replace('\n', " "));
    inv::clear(ctx, player, slot)?;
    Ok(Some((stack, line)))
}

fn warn_not_kept(slot: &Slot, e: &soulshale_plugin::Error) {
    soulshale_plugin::warn!("could not keep the item in {} over a death: {e}", slot.name());
}

/// Gives back what [`keep_items`] took. A line is only forgotten once its item was handed over.
pub(super) fn return_items(ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
    let entity = ctx.entity(player);
    // The inventory of a player who is still dead, such as one who left on the death screen, is
    // thrown away when they respawn. They get the items then.
    if entity.health()? <= 0.0 {
        return Ok(());
    }
    let Some(kept) = entity.get_data::<String>(KEPT)? else {
        return Ok(());
    };
    // One that fails must not take the others with it.
    let left = remaining(&kept, |slot, snbt| {
        let given = hand_over(ctx, player, slot, snbt);
        if let Err(e) = &given {
            soulshale_plugin::error!("an item kept over a death stays stored: {e}: {snbt}");
        }
        given.is_ok()
    });
    if left.is_empty() {
        entity.remove_data(KEPT)?;
    } else {
        entity.put_data(KEPT, left)?;
    }
    Ok(())
}

fn hand_over(ctx: &Ctx<'_>, player: Uuid, slot: &str, snbt: &str) -> Result<()> {
    let stack = ItemStack::from_snbt(snbt)?;
    let entity = ctx.entity(player);
    if entity.slot(slot).is_ok_and(|s| s.is_empty()) {
        entity.set_slot(slot, &stack)
    } else {
        ctx.player(player).give(&stack)
    }
}

/// The lines that were not handed over, among them those without a slot.
fn remaining(kept: &str, mut handed: impl FnMut(&str, &str) -> bool) -> String {
    kept.lines()
        .filter(|line| !line.split_once(' ').is_some_and(|(slot, snbt)| handed(slot, snbt)))
        .flat_map(|line| [line, "\n"])
        .collect()
}

pub(super) fn died(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &event::PlayerDeathEvent<'_>) -> Result<()> {
    let player = e.player();
    with_victim(engine, ctx, player, TriggerKind::Death, 1.0, e.killer());
    if let Some(killer) = some(e.killer()).filter(|k| !util::is(*k, player)) {
        let health = ctx.entity(player).max_health().unwrap_or(20.0);
        with_victim(engine, ctx, killer, TriggerKind::Kill, health, player);
    }
    if !e.keep_inventory() {
        keep_items(engine, ctx, player)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_named_twice_is_taken_once() {
        let slots = vec![(38, Slot::Chest), (0, Slot::MainHand), (0, Slot::Inventory(0))];
        assert_eq!(once_each(slots), [(0, Slot::MainHand), (38, Slot::Chest)]);
    }

    #[test]
    fn only_handed_over_items_are_forgotten() {
        let left = remaining("mainhand {a}\nhead {broken}\nnoise\n", |_, snbt| snbt == "{a}");
        assert_eq!(left, "head {broken}\nnoise\n");
        assert_eq!(remaining("feet {a}\n", |_, _| true), "");
    }
}
