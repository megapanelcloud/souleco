//! Crafting at a table, in the inventory and in crafters.
//!
//! The server computes a result from the recipes it knows; this decides whether it is right. A
//! recipe that takes one item of each slot is crafted by the server. One that takes more, which the
//! server cannot, is crafted here: take the parts, give the result, in one step of the player's
//! world, so nothing can come between.

use soulshale_plugin::abi::events::{click, craft_prepare, menu_flag};
use soulshale_plugin::abi::item_stack;
use soulshale_plugin::prelude::*;
use soulshale_plugin::{event, raw, registry_entry};

use crate::core::inv;
use crate::core::lookup::lent;
use crate::core::util::{direction, id, lock};
use crate::engine::trigger::{Slot, Trigger, TriggerData, TriggerKind};
use crate::items::definition::stack_size;
use crate::items::recipe::{Cell, Laid, Recipe, allowed};
use crate::items::{Items, Loaded};

/// How the keys of this module's recipes begin.
pub const KEYS: &str = "souleco:ecoitems/";
/// Items the game puts into its own recipes although they are custom, as the original allows it.
const HARMLESS: &str = "minecraft:shield";

/// The crafting grid of an open menu.
struct Grid {
    width: usize,
    cells: Vec<Option<Cell>>,
}

impl Grid {
    /// Whether a custom item is in it that the game must not use up as its material.
    fn has_custom(&self) -> bool {
        self.cells.iter().flatten().any(|c| c.custom.is_some() && !c.kind.name().is_ok_and(|k| k == HARMLESS))
    }
}

impl Items {
    /// A crafting table opened or another menu replaced it. Its slots cannot be told from those of
    /// the inventory later.
    pub(super) fn menu_opened(&self, player: Uuid, menu: &str, flags: u32) {
        let table = menu == "minecraft:crafting" && flags & menu_flag::PLUGIN == 0;
        let mut tables = lock(&self.tables);
        if table {
            tables.insert(id(player));
        } else {
            tables.remove(&id(player));
        }
    }

    /// The menu of a player closed.
    pub(super) fn menu_closed(&self, player: Uuid) {
        lock(&self.tables).remove(&id(player));
    }

    fn grid(&self, ctx: &Ctx<'_>, player: Uuid) -> Result<Grid> {
        let width = if lock(&self.tables).contains(&id(player)) { 3 } else { 2 };
        let menu = ctx.player(player).menu();
        let cells =
            (1..=9u32).take(width * width).map(|s| menu.slot(s).map(Cell::of)).collect::<Result<_>>()?;
        Ok(Grid { width, cells })
    }

    /// What a player can craft from a grid. Amounts need a table, as the inventory is not asked
    /// again between two crafts.
    fn craftable<'l>(
        loaded: &'l Loaded,
        player: Uuid,
        grid: &Grid,
    ) -> Option<(&'l std::sync::Arc<Recipe>, Laid)> {
        loaded.recipes.find(&grid.cells, grid.width, |r| {
            (grid.width == 3 || r.is_simple()) && allowed(player, r.permission.as_deref())
        })
    }

    /// Whether the server found a recipe it must not craft from this grid.
    fn is_wrong(server: &str, grid: &Grid) -> bool {
        server.starts_with(KEYS) || (server.starts_with("minecraft:") && grid.has_custom())
    }

    /// A result is computed: put the right one there.
    pub(super) fn craft_prepare(&self, ctx: &Ctx<'_>, e: &mut event::CraftPrepareEvent<'_>) -> Result<()> {
        if e.flags() & craft_prepare::CRAFTER != 0 {
            return Ok(());
        }
        let (loaded, player) = (self.loaded(), e.player());
        let grid = self.grid(ctx, player)?;
        match Self::craftable(&loaded, player, &grid) {
            Some((recipe, _)) if recipe.key == e.recipe() => {}
            Some((recipe, _)) => ctx.player(player).menu().set_slot(0, &recipe.result)?,
            None if !e.result().is_empty() && Self::is_wrong(e.recipe(), &grid) => {
                lent(e.result().handle()).set_count(0)?;
            }
            None => {}
        }
        Ok(())
    }

    /// A player takes a result.
    pub(super) fn craft(&self, ctx: &Ctx<'_>, e: &mut event::CraftEvent<'_>) -> Result<()> {
        let (loaded, player) = (self.loaded(), e.player());
        let grid = self.grid(ctx, player)?;
        match Self::craftable(&loaded, player, &grid) {
            Some((recipe, _)) if recipe.key == e.recipe() => {}
            Some((recipe, laid)) => {
                e.cancel();
                if by_hand(ctx, player, recipe, &laid, &grid, (e.click(), e.button()))? {
                    self.crafted(ctx, player, &recipe.result)?;
                }
            }
            None if Self::is_wrong(e.recipe(), &grid) => {
                e.cancel();
                ctx.player(player).menu().set_slot(0, &ItemStack::from_handle(item_stack::EMPTY))?;
            }
            None => {}
        }
        Ok(())
    }

    /// Runs the effects of crafting, which the engine skips for a cancelled click.
    fn crafted(&self, ctx: &Ctx<'_>, player: Uuid, result: &ItemStack) -> Result<()> {
        if let Some(set) = self.engine.wants(player, TriggerKind::Craft.bit()) {
            let world = ctx.entity(player).location()?.world;
            let data = TriggerData::new(TriggerKind::Craft, world, player).value(f64::from(result.count()?));
            self.engine.run(&set, &mut Trigger::new(&self.engine, ctx, data).item(result.handle()));
        }
        Ok(())
    }

    /// A crafter is about to craft.
    pub(super) fn crafter(&self, ctx: &Ctx<'_>, e: &mut event::CrafterCraftEvent<'_>) -> Result<()> {
        let ours = e.recipe().starts_with(KEYS);
        if !ours && !e.recipe().starts_with("minecraft:") {
            return Ok(());
        }
        let cells = ctx.world(e.world()).block_entity_at(e.pos()).contents()?;
        let grid = Grid { width: 3, cells: cells.into_iter().take(9).map(Cell::of).collect() };
        let right = if ours {
            let loaded = self.loaded();
            // Nobody stands behind a crafter whose permission could be asked.
            let found = loaded.recipes.find(&grid.cells, 3, |r| r.permission.is_none());
            found.is_some_and(|(r, _)| r.key == e.recipe())
        } else {
            !grid.has_custom()
        };
        if !right {
            e.cancel();
        }
        Ok(())
    }
}

/// Where a crafted result goes.
enum To {
    Cursor(u32),
    Inventory,
    Slot(Slot),
    Ground,
}

/// Crafts a recipe that takes several items of a slot. The click itself was cancelled. The parts
/// are taken before the result is given, so that a failure in between can never copy items.
/// Tells whether anything was crafted.
fn by_hand(
    ctx: &Ctx<'_>,
    player: Uuid,
    recipe: &Recipe,
    laid: &Laid,
    grid: &Grid,
    (kind, button): (u32, i32),
) -> Result<bool> {
    let result = &recipe.result;
    let (gives, size) = (result.count()?.max(1), stack_size(result));
    let used: Vec<(usize, &Cell, u32)> = grid
        .cells
        .iter()
        .enumerate()
        .filter_map(|(slot, cell)| {
            let part = recipe.parts.get((*laid.get(slot)?)?)?.as_ref()?;
            Some((slot, cell.as_ref()?, part.amount))
        })
        .collect();
    let most = used.iter().map(|(_, cell, amount)| cell.count / amount.max(&1)).min().unwrap_or(0);
    let menu = ctx.player(player).menu();
    let (times, to) = match kind {
        click::PICKUP => {
            let cursor = menu.cursor()?;
            let held = cursor.count()?;
            if held > 0 && (!cursor.same(result)? || held + gives > size) {
                return Ok(false);
            }
            (1, To::Cursor(held))
        }
        click::QUICK_MOVE => (most.min(room(ctx, player, result, size)? / gives), To::Inventory),
        click::SWAP => {
            let slot = match u8::try_from(button) {
                Ok(n @ 0..=8) => Slot::Inventory(n),
                Ok(40) => Slot::OffHand,
                _ => return Ok(false),
            };
            if !inv::get(ctx, player, slot)?.is_empty() {
                return Ok(false);
            }
            (1, To::Slot(slot))
        }
        click::THROW => (1, To::Ground),
        _ => return Ok(false),
    };
    if times == 0 || most == 0 {
        return Ok(false);
    }
    for (slot, cell, amount) in used {
        // The server computes the next result with each, and `craft_prepare` corrects it.
        let slot = u32::try_from(slot).unwrap_or(0) + 1;
        let (taken, rest) = (amount * times, remainder(cell.kind));
        let left = cell.count.saturating_sub(taken);
        match rest {
            Some(rest) if left == 0 => {
                rest.set_count(taken.min(stack_size(&rest)))?;
                menu.set_slot(slot, &rest)?;
            }
            rest => {
                cell.stack.set_count(left)?;
                menu.set_slot(slot, &cell.stack)?;
                if let Some(rest) = rest {
                    give(ctx, player, &rest, taken, stack_size(&rest))?;
                }
            }
        }
    }
    match to {
        To::Cursor(held) => {
            let stack = result.try_clone()?;
            stack.set_count(held + gives)?;
            menu.set_cursor(&stack)?;
        }
        To::Inventory => give(ctx, player, result, times * gives, size)?,
        To::Slot(slot) => inv::set(ctx, player, slot, result)?,
        To::Ground => throw(ctx, player, result)?,
    }
    Ok(true)
}

/// How many of a stack still fit into the inventory.
pub(super) fn room(ctx: &Ctx<'_>, player: Uuid, stack: &ItemStack, size: u32) -> Result<u32> {
    let mut room = 0;
    for there in inv::all(ctx, player, 36)? {
        if there.is_empty() {
            room += size;
        } else if there.same(stack)? {
            room += size.saturating_sub(there.count()?);
        }
    }
    Ok(room)
}

/// Gives a player `count` of a stack in stacks of `size`; what does not fit drops.
pub(super) fn give(ctx: &Ctx<'_>, player: Uuid, stack: &ItemStack, count: u32, size: u32) -> Result<()> {
    let mut left = count;
    while left > 0 {
        let now = left.min(size.max(1));
        let part = stack.try_clone()?;
        part.set_count(now)?;
        ctx.player(player).give(&part)?;
        left -= now;
    }
    Ok(())
}

/// Drops a stack at a place.
pub(super) fn drop_at(ctx: &Ctx<'_>, at: &Location, stack: &ItemStack) -> Result<()> {
    let nbt = format!("{{Item:{},PickupDelay:10s}}", stack.to_snbt()?);
    ctx.world(at.world).spawn(Key::of("minecraft:item")?, at.pos, 0.0, 0.0, &nbt).map(|_| ())
}

/// Throws a stack where a player looks, as the drop key does.
fn throw(ctx: &Ctx<'_>, player: Uuid, stack: &ItemStack) -> Result<()> {
    let at = ctx.entity(player).location()?;
    let (to, up) = (direction(at.yaw, at.pitch), ctx.entity(player).height()? * 0.85 - 0.3);
    let nbt = format!(
        "{{Item:{},PickupDelay:40s,Motion:[{:.3}d,{:.3}d,{:.3}d]}}",
        stack.to_snbt()?,
        to.x * 0.3,
        to.y * 0.3 + 0.1,
        to.z * 0.3
    );
    let pos = Vec3 { y: at.pos.y + up, ..at.pos };
    ctx.world(at.world).spawn(Key::of("minecraft:item")?, pos, 0.0, 0.0, &nbt).map(|_| ())
}

/// What stays of an item that is used up in a recipe, such as an empty bucket.
fn remainder(kind: Key) -> Option<ItemStack> {
    let facts = registry_entry("minecraft:item", &kind.name().ok()?).ok()?;
    let name = facts.split("\"crafting_remainder\"").nth(1)?.split('"').nth(1)?;
    ItemStack::of(name, 1).ok()
}

/// Lets a player discover recipes, so that the recipe book shows them.
pub(super) fn discover(ctx: &Ctx<'_>, player: Uuid, loaded: &Loaded) -> Result<()> {
    if !loaded.discover {
        return Ok(());
    }
    for recipe in loaded.recipes.iter() {
        if allowed(player, recipe.permission.as_deref()) {
            raw::recipes::discover(ctx, player, &recipe.key, true)?;
        }
    }
    Ok(())
}
