//! The functions for custom items.

use std::sync::Arc;

use soulshale_plugin::calls::Data;
use soulshale_plugin::data;
use soulshale_plugin::prelude::*;

use crate::core::i18n::Language;
use crate::core::text;
use crate::core::util::uuid_text;
use crate::items::Items;
use crate::items::commands::take;
use crate::items::crafting::{give, room};
use crate::items::definition::Item;
use crate::tools::table::{Id, STACKS, cut};
use crate::tools::{Done, No, Pending, Request, Start, count};

/// The player by name or UUID, who has to be online.
pub(crate) fn online(request: &Request<'_>) -> std::result::Result<(Uuid, String), No> {
    let typed = request.text("player")?;
    let found = match crate::tools::as_uuid(&typed) {
        Some(player) => Player::new(player).name().ok().map(|name| (player, name)),
        None => Player::find(&typed).ok().and_then(|p| p.name().ok().map(|name| (p.uuid(), name))),
    };
    found.ok_or_else(|| No::refused("offline", "No player of that name is online."))
}

/// Refuses what can neither get nor lose items: who is gone or dead.
pub(crate) fn holds_items(ctx: &Ctx<'_>, player: Uuid) -> std::result::Result<(), No> {
    if Player::new(player).name().is_err() {
        return Err(No::refused("offline", "The player is not online any more."));
    }
    // What a dead player is given or has is lost or lies on the ground.
    if ctx.entity(player).health()? <= 0.0 {
        return Err(No::refused("dead", "The player is dead right now."));
    }
    Ok(())
}

/// Gives a player `amount` of a stack, the way `give` of the commands does; how many found no
/// room and lie at their feet. Runs on their owner.
pub(crate) fn hand_out(
    ctx: &Ctx<'_>,
    player: Uuid,
    stack: &ItemStack,
    amount: u32,
    size: u32,
) -> std::result::Result<u32, No> {
    holds_items(ctx, player)?;
    let fit = room(ctx, player, stack, size)?;
    give(ctx, player, stack, amount, size)?;
    Ok(amount.saturating_sub(fit))
}

/// Refuses more than an inventory holds.
pub(crate) fn most(amount: u32, size: u32) -> std::result::Result<(), No> {
    if amount > STACKS.saturating_mul(size.max(1)) {
        return Err(No::refused("too-many", "At most 36 stacks of it at once."));
    }
    Ok(())
}

fn named(items: &Items, request: &Request<'_>) -> std::result::Result<Arc<Item>, No> {
    let id = request.text("item")?.to_ascii_lowercase();
    let found = items.loaded().stock.get(id.as_str()).cloned();
    found.ok_or_else(|| No::not_found("item"))
}

fn listed(item: &Item) -> Data {
    let name = text::plain(&Language::English.tr(&item.name));
    data!({
        "id": &*item.id,
        "name": cut(&name, 64),
        "item": item.kind.name().map(|n| n.to_string()).unwrap_or_default(),
        "rarity": item.rarity.as_deref(),
    })
}

pub(crate) fn now(items: Option<&Arc<Items>>, request: &Request<'_>) -> Done {
    let items = items.ok_or_else(|| No::not_found("module"))?;
    let loaded = items.loaded();
    let mut all: Vec<&Arc<Item>> = loaded.stock.values().collect();
    all.sort_by(|a, b| a.id.cmp(&b.id));
    let shown = all.get(request.page(all.len())?).unwrap_or_default();
    Ok(data!({
        "items": shown.iter().map(|i| listed(i)).collect::<Vec<Data>>(),
        "total": count(all.len()),
    }))
}

pub(crate) fn later(items: Option<&Arc<Items>>, request: &Request<'_>) -> Start {
    let items = items.ok_or_else(|| No::not_found("module"))?;
    let item = named(items, request)?;
    let (player, name) = online(request)?;
    let amount = request.whole("amount")?;
    match request.tool.id {
        Id::ItemGive => give_item(item, player, name, amount.unwrap_or(1)),
        Id::ItemTake => Ok(take_item(item, player, name, amount.unwrap_or(u32::MAX))),
        _ => Err(No::not_found("function")),
    }
}

fn give_item(item: Arc<Item>, player: Uuid, name: String, amount: u32) -> Start {
    most(amount, item.stack_size())?;
    Ok(Box::new(move |pending: Pending| {
        // The task runs where the player is; if it is dropped, the caller learns it is unclear.
        let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            match hand_out(ctx, player, &item.stack, amount, item.stack_size()) {
                Ok(dropped) => pending.changed(
                    data!({
                        "player": name,
                        "uuid": uuid_text(player),
                        "item": &*item.id,
                        "given": amount,
                        "dropped": dropped,
                    }),
                    None,
                ),
                Err(no) => pending.finish(Err(no)),
            }
            Ok(())
        });
    }))
}

fn take_item(item: Arc<Item>, player: Uuid, name: String, limit: u32) -> crate::tools::Job {
    Box::new(move |pending: Pending| {
        let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            let taken =
                holds_items(ctx, player).and_then(|()| take(ctx, player, &item.id, limit).map_err(No::from));
            let answer = |taken: u32| {
                data!({
                    "player": name,
                    "uuid": uuid_text(player),
                    "item": &*item.id,
                    "taken": taken,
                })
            };
            match taken {
                Ok(0) => pending.finish(Err(No::refused("none", "They have none of it."))),
                Ok(taken) => {
                    let before = format!("had {taken} of {} taken", item.id);
                    pending.changed(answer(taken), Some((player, before)));
                }
                Err(no) => pending.finish(Err(no)),
            }
            Ok(())
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_most_an_inventory_full() {
        assert!(most(36, 1).is_ok() && most(37, 1).is_err());
        assert!(most(2304, 64).is_ok() && most(2305, 64).is_err());
    }
}
