//! The event handlers of the module.

use super::*;

macro_rules! handlers {
    ($s:ident, $items:ident; $(
        $event:ty $(, $option:ident($($value:expr)?))* ; $needed:expr => |$i:pat_param, $ctx:pat_param, $e:pat_param| $body:expr;
    )*) => {{
        $(
            let items = Arc::clone($items);
            let switch = Switch::default();
            let on = switch.clone();
            let sub = $s.load.on::<$event>()$(.$option($($value)?))*.handle(move |_, $ctx, $e| {
                if !on.is_on() {
                    return Ok(());
                }
                let $i = &items;
                $body
            })?;
            lock(&$items.handlers).push(Handler { sub, needed: $needed, switch });
        )*
    }};
}

pub(super) fn handlers(s: &mut Setup<'_>, items: &Arc<Items>) -> Result<()> {
    // Vanilla recipes must not use custom items up as their material, so crafting is watched as
    // soon as there are items.
    let some: Needed = |l| !l.stock.is_empty();
    handlers! { s, items;
        event::CraftPrepare, nested(); some => |i, ctx, e| i.craft_prepare(ctx, e);
        event::CraftItem; some => |i, ctx, e| i.craft(ctx, e);
        event::CrafterCraft; some => |i, ctx, e| i.crafter(ctx, e);
        event::InventoryOpen, nested(), priority(Priority::MONITOR), ignore_cancelled(); some => |i, _, e| {
            i.menu_opened(e.player(), e.menu_type(), e.flags());
            i.storage_opened(e)
        };
        event::InventoryClose, nested(); some => |i, _, e| {
            i.menu_closed(e.player());
            Ok(())
        };
        event::PlayerJoin; some => |i, ctx, e| {
            i.update_inventory(ctx, e.player())?;
            crafting::discover(ctx, e.player(), &i.loaded())
        };
        event::PlayerLeave; some => |i, _, e| {
            i.menu_closed(e.player());
            lock(&i.anvils).remove(&id(e.player()));
            lock(&i.dialogs).remove(&id(e.player()));
            Ok(())
        };
        event::EntityPickupItem, priority(Priority::MONITOR), ignore_cancelled();
            |l| l.auto_update && !l.stock.is_empty() => |i, _, e| i.picked_up(e);
        event::FurnaceSmelt; |l| l.uses.cooks => |i, _, e| {
            i.cooked(e);
            Ok(())
        };
        event::CampfireCook; |l| l.uses.cooks => |i, _, e| {
            i.cooked(e);
            Ok(())
        };
        event::FurnaceBurn; |l| l.uses.burns || l.uses.fuels => |i, _, e| {
            i.burn(e);
            Ok(())
        };
        event::PrepareResult, nested(); |l| l.uses.cuts => |i, ctx, e| i.result(ctx, e);
        event::AnvilPrepare, nested(); |l| l.uses.anvils => |i, ctx, e| i.anvil(ctx, e);
        event::BrewingStart; |l| l.uses.brews => |i, _, e| {
            i.brewing(e);
            Ok(())
        };
        event::InventoryClick; |l| l.uses.gated || l.uses.anvils => |i, ctx, e| i.take_result(ctx, e);
        event::BlockDrop, nested(), ignore_cancelled(); |l| l.loot.uses()[0] => |i, ctx, e| i.block_loot(ctx, e);
        event::EntityDrops, nested(); |l| l.loot.uses()[1] => |i, ctx, e| i.mob_loot(ctx, e);
        event::PlayerFish, priority(Priority::LOW), ignore_cancelled();
            |l| l.loot.uses()[2] => |i, ctx, e| i.fish_loot(ctx, e);
        event::BlockPlace, ignore_cancelled(); |l| l.uses.places => |_, _, e| {
            Items::place(e);
            Ok(())
        };
        event::EntityShootBow, ignore_cancelled(); |l| l.uses.shoots || l.uses.keeps => |i, ctx, e| i.shoot(ctx, e);
        event::ItemDamage, priority(Priority::HIGHEST), ignore_cancelled(); |l| l.uses.keeps => |i, _, e| {
            i.wear(e);
            Ok(())
        };
        event::BlockBreak, ignore_cancelled(); |l| l.uses.keeps => |i, ctx, e| i.dig(ctx, e);
        event::EntityDamage, priority(Priority::HIGHEST), ignore_cancelled();
            |l| l.uses.keeps => |i, ctx, e| i.hit(ctx, e);
        event::PlayerCustomClick; |l| !l.dialogs.is_empty() => |i, ctx, e| i.dialog_click(ctx, e);
    }
    Ok(())
}
