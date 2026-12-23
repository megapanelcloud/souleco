//! Menus with a result: smithing, stonecutter, anvil, brewing stand.

use soulshale_plugin::abi::events::click;

use super::*;

/// A repaired item, its cost in levels and how many of the material it takes: a quarter of the
/// durability each, as the game repairs. `None` when there is nothing to repair.
pub(super) fn repaired(
    item: &Arc<Item>,
    base: &Cell,
    material: &Cell,
    name: &str,
) -> Result<Option<(ItemStack, i32, u32)>> {
    let worn = number(&base.stack, "minecraft:damage").unwrap_or(0);
    let units = units(worn, item.max_damage, material.count);
    if units == 0 || base.count != 1 {
        return Ok(None);
    }
    let result = base.stack.try_clone()?;
    let quarter = (item.max_damage / 4).max(1);
    let taken = i32::try_from(units).unwrap_or(1);
    result.set_component("minecraft:damage", &(worn - quarter.saturating_mul(taken)).max(0).to_string())?;
    let before = number(&base.stack, "minecraft:repair_cost").unwrap_or(0).max(0);
    let mut cost = before.saturating_add(taken);
    let shown = base.stack.component("minecraft:custom_name").ok();
    let typed = name.trim();
    if typed.is_empty() {
        if shown.is_some() {
            result.set_component("minecraft:custom_name", "")?;
            cost += 1;
        }
    } else {
        let new = result.try_clone()?;
        new.apply(&ItemMeta::new().name(Text::plain(typed)))?;
        // The field holds the name the item has until something is typed.
        let has = shown.or_else(|| base.stack.component("minecraft:item_name").ok());
        if has.is_none_or(|h| words(&h).trim() != typed) {
            cost += 1;
            result.set_component("minecraft:custom_name", &new.component("minecraft:custom_name")?)?;
        }
    }
    result.set_component("minecraft:repair_cost", &before.saturating_mul(2).saturating_add(1).to_string())?;
    Ok(Some((result, cost, units)))
}

/// How many of `count` repair items an item with this wear needs.
pub(super) fn units(worn: i32, max: i32, count: u32) -> u32 {
    if worn <= 0 || max <= 0 {
        return 0;
    }
    u32::try_from(worn).unwrap_or(0).div_ceil(u32::try_from((max / 4).max(1)).unwrap_or(1)).min(count)
}

impl Items {
    /// A smithing table or stonecutter computed its result.
    pub(crate) fn result(&self, ctx: &Ctx<'_>, e: &mut event::ResultPrepareEvent<'_>) -> Result<()> {
        let (station, inputs, slot) = match e.menu_type() {
            "minecraft:smithing" => (Station::SmithingTable, 3, 3),
            "minecraft:stonecutter" => (Station::Stonecutter, 1, 1),
            _ => return Ok(()),
        };
        let (loaded, player) = (self.loaded(), e.player());
        let menu = ctx.player(player).menu();
        let cells = (0..inputs).map(|s| menu.slot(s).map(Cell::of)).collect::<Result<Vec<_>>>()?;
        let may = |r: &&StationRecipe| r.holds(&cells) && allowed(player, r.permission.as_deref());
        if station == Station::SmithingTable
            && let Some(recipe) = loaded.at(station).find(may)
        {
            // The server would keep what the base item had.
            return menu.set_slot(slot, &recipe.result);
        }
        if !e.result().is_empty() && loaded.making(station, e.result().handle()).is_some_and(|r| !may(&r)) {
            lent(e.result().handle()).set_count(0)?;
        }
        Ok(())
    }

    /// An anvil computed its result.
    pub(crate) fn anvil(self: &Arc<Self>, ctx: &Ctx<'_>, e: &mut event::AnvilPrepareEvent<'_>) -> Result<()> {
        let (loaded, player) = (self.loaded(), e.player());
        let menu = ctx.player(player).menu();
        let cells = [Cell::of(menu.slot(0)?), Cell::of(menu.slot(1)?)];
        let Some(base) = &cells[0] else {
            return Ok(());
        };
        let found = loaded.at(Station::Anvil).find(|r| {
            // Taking the result uses up the whole base.
            r.holds(&cells)
                && r.parts.first().is_some_and(|p| p.as_ref().is_some_and(|p| p.amount == base.count))
                && allowed(player, r.permission.as_deref())
        });
        let (result, cost, uses) = match found {
            Some(recipe) => {
                let uses = recipe.parts.get(1).and_then(|p| p.as_ref()).map_or(0, |p| p.amount);
                (recipe.result.try_clone()?, recipe.cost, uses)
            }
            None => {
                let item =
                    base.custom.as_deref().and_then(|id| loaded.stock.get(id.strip_prefix("ecoitems:")?));
                let (Some(item), Some(material)) = (item, &cells[1]) else {
                    return Ok(());
                };
                if !item.repair.matches(material.stack.handle()) {
                    return Ok(());
                }
                match repaired(item, base, material, e.name())? {
                    Some(repaired) => repaired,
                    None => return Ok(()),
                }
            }
        };
        let creative = ctx.player(player).game_mode()? == 1;
        if cost >= TOO_EXPENSIVE && !creative {
            return menu.set_slot(2, &ItemStack::from_handle(soulshale_plugin::abi::item_stack::EMPTY));
        }
        menu.set_slot(2, &result)?;
        e.set_cost(cost);
        // How many of the material it takes can only be told after the event.
        lock(&self.anvils).insert(id(player));
        let items = Arc::clone(self);
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            lock(&items.anvils).remove(&id(player));
            let menu = ctx.player(player).menu();
            // The player may have closed it.
            let Ok(state) = menu.anvil() else {
                return Ok(());
            };
            menu.set_anvil(&AnvilState { repair_item_count_cost: i32::try_from(uses).unwrap_or(1), ..state })
        })
        .map(|_| ())
    }

    /// A brewing stand starts: the time of the recipe. The event tells the ingredient only.
    pub(crate) fn brewing(&self, e: &mut event::CookStartEvent<'_>) {
        let loaded = self.loaded();
        let Some(reagent) = cell(e.input().handle()) else {
            return;
        };
        let takes = |r: &&StationRecipe| matches!(r.parts.get(1), Some(Some(p)) if p.is(&reagent));
        if let Some(recipe) = loaded.at(Station::BrewingStand).find(takes) {
            e.set_ticks(recipe.ticks);
        }
    }

    /// A click on the result of an anvil, or of a furnace or brewing stand somebody else may have
    /// filled.
    pub(crate) fn take_result(&self, ctx: &Ctx<'_>, e: &mut event::ClickEvent<'_>) -> Result<()> {
        if e.click() == click::PICKUP_ALL {
            return self.collect_result(ctx, e);
        }
        if e.item().is_empty() {
            return Ok(());
        }
        if e.menu_type() == "minecraft:anvil" {
            // One in the same moment as the last change would take all of the material.
            if e.slot() == 2 && lock(&self.anvils).contains(&id(e.player())) {
                e.cancel();
            }
            return Ok(());
        }
        let Some((station, slots)) = Station::results(e.menu_type()) else {
            return Ok(());
        };
        if !slots.contains(&e.slot()) {
            return Ok(());
        }
        let loaded = self.loaded();
        if let Some(recipe) = loaded.making(station, e.item().handle())
            && !allowed(e.player(), recipe.permission.as_deref())
        {
            e.cancel();
            self.lang.send(e.player(), "no-permission", &[]);
        }
        Ok(())
    }

    /// A double click collects items like the one on the cursor from a whole furnace or stand,
    /// its result too.
    fn collect_result(&self, ctx: &Ctx<'_>, e: &mut event::ClickEvent<'_>) -> Result<()> {
        let Some((station, slots)) = Station::results(e.menu_type()) else {
            return Ok(());
        };
        let loaded = self.loaded();
        for slot in slots {
            let stack = ctx.player(e.player()).menu_slot(u32::try_from(slot).unwrap_or(0))?;
            if !stack.is_empty()
                && let Some(recipe) = loaded.making(station, stack.handle())
                && !allowed(e.player(), recipe.permission.as_deref())
            {
                e.cancel();
                self.lang.send(e.player(), "no-permission", &[]);
                break;
            }
        }
        Ok(())
    }
}
