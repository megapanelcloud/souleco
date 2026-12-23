//! The inventory of a player by slot number.
//!
//! The server also finds slots by name (`weapon.mainhand`), but builds a table of all names for
//! every call; numbers cost nothing.

use soulshale_plugin::abi::inventories::{Holder, SlotContent, holder};
use soulshale_plugin::abi::{self, BlockPos, Uuid, WorldHandle, item_stack};
use soulshale_plugin::prelude::*;
use soulshale_plugin::raw;

use crate::engine::trigger::Slot;

/// The slots of a player: 0 to 8 the hotbar, 9 to 35 the rest, 36 to 39 the armor from the feet
/// up, 40 the off hand.
pub const SLOTS: usize = 41;

fn of(player: Uuid) -> Holder {
    Holder {
        size: abi::size_of::<Holder>(),
        kind: holder::ENTITY,
        entity: player,
        pos: BlockPos { x: 0, y: 0, z: 0 },
        world: WorldHandle { index: 0, generation: 0 },
        container: 0,
    }
}

/// The number of a slot; `None` for [`Slot::None`].
pub fn number(ctx: &Ctx<'_>, player: Uuid, slot: Slot) -> Result<Option<u32>> {
    Ok(Some(match slot {
        Slot::None => return Ok(None),
        Slot::MainHand => u32::try_from(ctx.player(player).selected_slot()?).unwrap_or(0).min(8),
        Slot::Feet => 36,
        Slot::Legs => 37,
        Slot::Chest => 38,
        Slot::Head => 39,
        Slot::OffHand => 40,
        Slot::Inventory(n) => u32::from(n),
    }))
}

/// A copy of the stack in a slot.
pub fn get(ctx: &Ctx<'_>, player: Uuid, slot: Slot) -> Result<ItemStack> {
    let mut out = [item_stack::EMPTY];
    if let Some(n) = number(ctx, player, slot)? {
        raw::inventories::slots(ctx, &of(player), n, &mut out)?;
    }
    let [stack] = out;
    Ok(ItemStack::from_handle(stack))
}

/// Puts a copy of a stack into a slot.
pub fn set(ctx: &Ctx<'_>, player: Uuid, slot: Slot, stack: &ItemStack) -> Result<()> {
    match number(ctx, player, slot)? {
        Some(n) => raw::inventories::set_slots(ctx, &of(player), n, &[stack.handle()]),
        None => Ok(()),
    }
}

/// Empties a slot.
pub fn clear(ctx: &Ctx<'_>, player: Uuid, slot: Slot) -> Result<()> {
    set(ctx, player, slot, &ItemStack::from_handle(item_stack::EMPTY))
}

/// Copies of the first `count` stacks (at most [`SLOTS`]) in one call.
pub fn all(ctx: &Ctx<'_>, player: Uuid, count: usize) -> Result<Vec<ItemStack>> {
    let mut out = vec![item_stack::EMPTY; count.min(SLOTS)];
    raw::inventories::slots(ctx, &of(player), 0, &mut out)?;
    Ok(out.into_iter().map(ItemStack::from_handle).collect())
}

/// The stack in a slot if it is more than a plain item, see [`special`].
pub fn special_at(ctx: &Ctx<'_>, player: Uuid, slot: Slot) -> Result<Option<ItemStack>> {
    let mut out = [SlotContent { item: 0, count: 0, stack: item_stack::EMPTY }];
    if let Some(n) = number(ctx, player, slot)? {
        raw::inventories::slot_contents(ctx, &of(player), n, &mut out)?;
    }
    let [content] = out;
    Ok(Some(ItemStack::from_handle(content.stack)).filter(|s| !s.is_empty()))
}

/// The stacks that are more than a plain item (enchanted, named, custom), by slot number, in one
/// call. Plain items, most of an inventory, cost nothing.
pub fn special(ctx: &Ctx<'_>, player: Uuid) -> Result<Vec<(u8, ItemStack)>> {
    let empty = SlotContent { item: 0, count: 0, stack: item_stack::EMPTY };
    let mut out = [empty; SLOTS];
    raw::inventories::slot_contents(ctx, &of(player), 0, &mut out)?;
    Ok((0u8..)
        .zip(out)
        .map(|(i, content)| (i, ItemStack::from_handle(content.stack)))
        .filter(|(_, stack)| !stack.is_empty())
        .collect())
}

/// The stacks that are more than a plain item among the first `count` slots of a player's open
/// menu, in slot order.
pub fn special_in_menu(ctx: &Ctx<'_>, player: Uuid, count: u32) -> Result<Vec<ItemStack>> {
    let empty = SlotContent { item: 0, count: 0, stack: item_stack::EMPTY };
    let mut out = vec![empty; count as usize];
    let menu = Holder { kind: holder::MENU, ..of(player) };
    raw::inventories::slot_contents(ctx, &menu, 0, &mut out)?;
    Ok(out.into_iter().map(|c| ItemStack::from_handle(c.stack)).filter(|s| !s.is_empty()).collect())
}
