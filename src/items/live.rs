//! What happens to items in the hands of players: updates of outdated ones, items that only look
//! like their material, and those that do not break.

use crate::core::i18n;
use std::sync::Arc;

use soulshale_plugin::abi::events::menu_flag;
use soulshale_plugin::abi::inventories::{Holder, SlotContent, holder};
use soulshale_plugin::prelude::*;
use soulshale_plugin::{abi, event, raw};

use crate::core::inv;
use crate::core::lookup::lent;
use crate::core::text;
use crate::core::util::{failed, some};
use crate::engine::trigger::Slot;
use crate::items::Items;
use crate::items::definition::{Item, number};
use crate::items::update::{id_of, is_old, renew};

/// The entity data of a projectile a broken weapon shot.
const BROKEN_KEY: &str = "souleco:broken";
/// The menus of containers that keep items.
const STORAGES: [&str; 5] = ["generic_9x", "shulker_box", "hopper", "generic_3x3", "crafter_3x3"];

impl Items {
    /// The item a lent stack is.
    pub(super) fn item_of(&self, stack: abi::ItemStack) -> Option<Arc<Item>> {
        let id = id_of(stack)?;
        self.loaded().stock.get(id.as_str()).cloned()
    }

    /// The current copy of an outdated one.
    fn renewed(&self, stack: &ItemStack) -> Option<ItemStack> {
        let item = self.item_of(stack.handle()).filter(|item| is_old(stack, item))?;
        renew(stack, &item).map_err(|e| failed(format_args!("updating {}", item.id), &e)).ok()
    }

    /// Brings the items in a player's inventory up to date.
    pub(super) fn update_inventory(&self, ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
        if !self.loaded().auto_update {
            return Ok(());
        }
        for (slot, stack) in inv::special(ctx, player)? {
            if let Some(new) = self.renewed(&stack) {
                inv::set(ctx, player, Slot::Inventory(slot), &new)?;
            }
        }
        Ok(())
    }

    /// The same after the current event.
    pub(super) fn update_later(self: &Arc<Self>, player: Uuid) -> Result<()> {
        let items = Arc::clone(self);
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| items.update_inventory(ctx, player))
            .map(|_| ())
    }

    /// A container opened: its items, too, once it is open.
    pub(super) fn storage_opened(self: &Arc<Self>, e: &event::MenuEvent<'_>) -> Result<()> {
        let menu = e.menu_type().trim_start_matches("minecraft:");
        if e.flags() & menu_flag::PLUGIN != 0
            || !self.loaded().auto_update
            || !STORAGES.iter().any(|s| menu.starts_with(s))
        {
            return Ok(());
        }
        let (items, player) = (Arc::clone(self), e.player());
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| items.update_menu(ctx, player)).map(|_| ())
    }

    fn update_menu(&self, ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
        let menu = ctx.player(player).menu();
        // The player's own 36 slots come last and are up to date.
        let size = menu.size()?.saturating_sub(36).min(54);
        let empty = SlotContent { item: 0, count: 0, stack: abi::item_stack::EMPTY };
        let mut slots = vec![empty; size as usize];
        let of = Holder {
            size: abi::size_of::<Holder>(),
            kind: holder::MENU,
            entity: player,
            pos: BlockPos { x: 0, y: 0, z: 0 },
            world: WorldHandle { index: 0, generation: 0 },
            container: 0,
        };
        raw::inventories::slot_contents(ctx, &of, 0, &mut slots)?;
        // Taken over first, so that each is given back whatever happens.
        let stacks: Vec<(u32, ItemStack)> =
            (0..).zip(slots.into_iter().map(|s| ItemStack::from_handle(s.stack))).collect();
        for (slot, stack) in stacks.iter().filter(|(_, s)| !s.is_empty()) {
            if let Some(new) = self.renewed(stack) {
                menu.set_slot(*slot, &new)?;
            }
        }
        Ok(())
    }

    /// Something is picked up.
    pub(super) fn picked_up(self: &Arc<Self>, e: &event::PickupEvent<'_>) -> Result<()> {
        let stack = e.item().handle();
        match self.item_of(stack) {
            Some(item) if is_old(&lent(stack), &item) && self.engine.player(e.entity()).is_some() => {
                self.update_later(e.entity())
            }
            _ => Ok(()),
        }
    }

    /// A custom item is no block, whatever its material.
    pub(super) fn place(e: &mut event::PlayerBlockEvent<'_>) {
        if id_of(e.item().handle()).is_some() {
            e.cancel();
        }
    }

    /// A player shoots.
    pub(super) fn shoot(&self, ctx: &Ctx<'_>, e: &mut event::ShootBowEvent<'_>) -> Result<()> {
        let player = e.shooter();
        if self.engine.player(player).is_none() {
            return Ok(());
        }
        if id_of(e.consumable().handle()).is_some() {
            // Custom items are no ammunition. The server uses it up all the same, unless the shot
            // costs none (infinity, creative mode), which this component tells.
            let shot = e.consumable().to_owned()?;
            e.cancel();
            if shot.component("minecraft:intangible_projectile").is_err() {
                shot.set_count(1)?;
                ctx.player(player).give(&shot)?;
            }
            return Ok(());
        }
        if self.is_broken(e.bow().handle())
            && let Some(projectile) = some(e.projectile())
        {
            ctx.entity(projectile).put_data(BROKEN_KEY, true)?;
        }
        Ok(())
    }

    /// Whether a stack is at its last point of durability and stays there.
    fn is_broken(&self, stack: abi::ItemStack) -> bool {
        self.item_of(stack).is_some_and(|item| item.keep && left(stack, &item) <= 0)
    }

    /// An item wears: one that is kept stops before it breaks.
    pub(super) fn wear(&self, e: &mut event::ItemDamageEvent<'_>) {
        let stack = e.item().handle();
        let Some(item) = self.item_of(stack).filter(|item| item.keep) else {
            return;
        };
        let left = left(stack, &item);
        if e.damage() > left {
            if left <= 0 {
                e.cancel();
            } else {
                e.set_damage(left);
            }
        }
    }

    /// A broken tool breaks no blocks.
    pub(super) fn dig(&self, ctx: &Ctx<'_>, e: &mut event::PlayerBlockEvent<'_>) -> Result<()> {
        let tool = inv::special_at(ctx, e.player(), Slot::MainHand)?;
        if tool.is_some_and(|t| self.is_broken(t.handle())) {
            e.cancel();
            self.tell_broken(e.player())?;
        }
        Ok(())
    }

    /// A broken weapon deals one damage.
    pub(super) fn hit(&self, ctx: &Ctx<'_>, e: &mut event::EntityDamageEvent<'_>) -> Result<()> {
        let (Some(attacker), Some(direct)) = (some(e.attacker()), some(e.direct())) else {
            return Ok(());
        };
        if e.amount() <= 1.0 || self.engine.player(attacker).is_none() {
            return Ok(());
        }
        let broken = if crate::core::util::is(attacker, direct) {
            inv::special_at(ctx, attacker, Slot::MainHand)?.is_some_and(|w| self.is_broken(w.handle()))
        } else {
            // The game itself throws no trident at its last point.
            ctx.entity(direct).get_data::<bool>(BROKEN_KEY)?.unwrap_or(false)
        };
        if broken {
            e.set_amount(1.0);
            self.tell_broken(attacker)?;
        }
        Ok(())
    }

    fn tell_broken(&self, player: Uuid) -> Result<()> {
        let line = self.lang.word(i18n::of(player), "messages.item-broken", &[]);
        if line.is_empty() {
            return Ok(());
        }
        Player::new(player).action_bar(text::colored(&line))
    }
}

/// How much more an item can wear without breaking.
fn left(stack: abi::ItemStack, item: &Item) -> i32 {
    let stack = lent(stack);
    let max = number(&stack, "minecraft:max_damage").unwrap_or(item.max_damage);
    if max <= 0 {
        return i32::MAX;
    }
    max - 1 - number(&stack, "minecraft:damage").unwrap_or(0)
}
