//! What the commands do.

use super::*;

/// Takes up to `limit` of an item from a player; how many there were.
pub(in crate::items) fn take(ctx: &Ctx<'_>, player: Uuid, id: &str, limit: u32) -> Result<u32> {
    let mut taken = 0;
    for (slot, stack) in inv::special(ctx, player)? {
        if taken >= limit {
            break;
        }
        if id_of(stack.handle()).is_none_or(|i| i != id) {
            continue;
        }
        let has = stack.count()?;
        let now = has.min(limit - taken);
        stack.set_count(has - now)?;
        inv::set(ctx, player, Slot::Inventory(slot), &stack)?;
        taken += now;
    }
    Ok(taken)
}

impl Items {
    pub(super) fn needs_player(&self, inv: &Invocation<'_>) -> Option<Uuid> {
        if let Sender::Player(player) = inv.sender() {
            Some(player)
        } else {
            self.lang.reply(inv, "not-player", &[]);
            None
        }
    }

    pub(super) fn named_item(&self, inv: &Invocation<'_>) -> Option<Arc<Item>> {
        let id = inv.string("item").unwrap_or("").to_ascii_lowercase();
        let found = self.loaded().stock.get(id.as_str()).cloned();
        if found.is_none() {
            self.lang.reply(inv, "invalid-item", &[]);
        }
        found
    }

    /// The players a command names, or the one who runs it.
    pub(super) fn named_players(&self, inv: &Invocation<'_>) -> Vec<Uuid> {
        let mut players = inv.players("player");
        if players.is_empty()
            && let Sender::Player(player) = inv.sender()
        {
            players.push(player);
        }
        if players.is_empty() {
            self.lang.reply(inv, "invalid-player", &[]);
        }
        players
    }

    pub(super) fn command_give(items: &Arc<Items>, inv: &Invocation<'_>) -> Result<i32> {
        let (Some(item), players) = (items.named_item(inv), items.named_players(inv)) else {
            return Ok(0);
        };
        let amount = count(inv).unwrap_or(1);
        for player in &players {
            let (item, player) = (Arc::clone(&item), *player);
            // Each on the world the player is in.
            scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                give(ctx, player, &item.stack, amount, item.stack_size())
            })?;
        }
        if !players.is_empty() {
            items.lang.reply(inv, "give-success", &[("item", &item.id), ("recipient", &names(&players))]);
        }
        Ok(i32::try_from(players.len()).unwrap_or(0))
    }

    pub(super) fn command_take(items: &Arc<Items>, inv: &Invocation<'_>) -> Result<i32> {
        let (Some(item), players) = (items.named_item(inv), items.named_players(inv)) else {
            return Ok(0);
        };
        let limit = count(inv).unwrap_or(u32::MAX);
        let sender = inv.sender();
        for player in &players {
            let (items, item, player) = (Arc::clone(items), Arc::clone(&item), *player);
            scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                let taken = take(ctx, player, &item.id, limit)?.to_string();
                let name = names(&[player]);
                let values = [("amount", taken.as_str()), ("item", &item.id), ("recipient", &name)];
                match sender {
                    Sender::Player(to) => items.lang.send(to, "took-items", &values),
                    // The command is over; the console reads the log.
                    _ => soulshale_plugin::info!(
                        "{}",
                        text::plain(&items.lang.raw("messages.took-items", &values))
                    ),
                }
                Ok(())
            })?;
        }
        Ok(i32::try_from(players.len()).unwrap_or(0))
    }

    pub(super) fn command_drop(items: &Arc<Items>, inv: &Invocation<'_>) -> Result<i32> {
        let Some(item) = items.named_item(inv) else {
            return Ok(0);
        };
        let stack = item.stack(count(inv).unwrap_or(1).min(item.stack_size()))?;
        if let Some(player) = inv.players("player").first().copied() {
            scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                drop_at(ctx, &ctx.entity(player).location()?, &stack)
            })?;
        } else if let (Some(pos), Some(world)) =
            (inv.vec3("position"), inv.world_arg("world").or_else(|| inv.world()))
        {
            scheduler::run_on(Owner::of_block(world, crate::core::util::block_at(pos)), 0, move |ctx| {
                drop_at(ctx, &Location { world, pos, yaw: 0.0, pitch: 0.0 }, &stack)
            })?;
        } else {
            items.lang.reply(inv, "invalid-location", &[]);
            return Ok(0);
        }
        items.lang.reply(inv, "dropped-item", &[("item", &item.id)]);
        Ok(1)
    }

    pub(super) fn command_totem(items: &Arc<Items>, inv: &Invocation<'_>) -> Result<i32> {
        let (Some(item), players) = (items.named_item(inv), items.named_players(inv)) else {
            return Ok(0);
        };
        for player in &players {
            let (item, player) = (Arc::clone(&item), *player);
            scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                // The client shows what it holds that protects from death. It only believes to
                // hold this: the real inventory is never touched, so nothing can be copied.
                let shown = item.stack.try_clone()?;
                shown.set_component("minecraft:death_protection", "{}")?;
                let network = i32::try_from(ctx.entity(player).network_id()?).unwrap_or(0);
                let view = Player::new(player).view();
                view.equipment(network, &Equipment::new().set(EquipmentSlot::OffHand, &shown))?;
                view.animate(network, Animation::EntityEvent(TOTEM))?;
                ctx.player(player).resend_inventory()
            })?;
        }
        if !players.is_empty() {
            items.lang.reply(inv, "totem-played", &[("item", &item.id), ("recipient", &names(&players))]);
        }
        Ok(i32::try_from(players.len()).unwrap_or(0))
    }

    pub(super) fn command_dialog(items: &Arc<Items>, inv: &Invocation<'_>) -> Result<i32> {
        let id = inv.string("dialog").unwrap_or("").to_ascii_lowercase();
        let Some(dialog) = items.loaded().dialogs.get(&id).cloned() else {
            items.lang.reply(inv, "invalid-dialog", &[]);
            return Ok(0);
        };
        let players = items.named_players(inv);
        for player in &players {
            let (items, dialog, player) = (Arc::clone(items), Arc::clone(&dialog), *player);
            scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                items.show_dialog(ctx, player, &dialog)
            })?;
        }
        Ok(i32::try_from(players.len()).unwrap_or(0))
    }

    /// The stack in the hand of the player who runs a command.
    pub(super) fn held(&self, ctx: &Ctx<'_>, inv: &Invocation<'_>) -> Result<Option<(Uuid, ItemStack)>> {
        let Some(player) = self.needs_player(inv) else {
            return Ok(None);
        };
        let stack = inv::get(ctx, player, Slot::MainHand)?;
        if stack.is_empty() {
            self.lang.reply(inv, "must-hold-item", &[]);
            return Ok(None);
        }
        Ok(Some((player, stack)))
    }

    pub(super) fn command_rename(&self, ctx: &Ctx<'_>, inv: &Invocation<'_>) -> Result<i32> {
        let Some((player, stack)) = self.held(ctx, inv)? else {
            return Ok(0);
        };
        let name = inv.string("name").unwrap_or("");
        let name = text::external(Some(player), name);
        stack.apply(&ItemMeta::new().name(text::item(&name)))?;
        inv::set(ctx, player, Slot::MainHand, &stack)?;
        self.lang.reply(inv, "renamed", &[("name", &name)]);
        Ok(1)
    }

    /// Repairs the held item or sets how much it has left.
    pub(super) fn command_wear(&self, ctx: &Ctx<'_>, inv: &Invocation<'_>, left: Option<i32>) -> Result<i32> {
        let Some((player, stack)) = self.held(ctx, inv)? else {
            return Ok(0);
        };
        let max = number(&stack, "minecraft:max_damage").unwrap_or(0);
        if max <= 0 {
            self.lang.reply(inv, "not-damageable", &[]);
            return Ok(0);
        }
        let left = left.unwrap_or(max).clamp(0, max);
        stack.set_component("minecraft:damage", &(max - left).to_string())?;
        inv::set(ctx, player, Slot::MainHand, &stack)?;
        let (left_text, max_text) = (left.to_string(), max.to_string());
        let name = if inv.int("remaining").is_some() { "durability-set" } else { "repaired" };
        self.lang.reply(inv, name, &[("durability", &left_text), ("max", &max_text)]);
        Ok(1)
    }
}
