//! Telekinesis: the items move to the player, who picks them up like any other item. For a moment
//! nobody else can, or whoever stands close and joined first would get them all.

use std::sync::{Arc, Mutex};

use soulshale_plugin::abi::Uuid;
use soulshale_plugin::prelude::*;

use crate::core::util::{FastMap, Id, lock};
use crate::core::{inv, util};
use crate::engine::Engine;
use crate::engine::delivery::{Waiting, release};
use crate::engine::room::Room;

/// How long a fetched item belongs to its player. What is still there then, because the inventory
/// filled up or another plugin forbids the pickup, is for everybody.
const OWN_TICKS: u64 = 40;
/// The slots that take any item: hotbar and the rows above.
const STORAGE: usize = 36;

/// What is left of the inventories that items were sent to. The deliveries of one tick share it:
/// nothing of theirs is picked up yet, so the inventory alone would promise the same slot again.
/// A player has an entry until that tick is over, without a room while a delivery works with it.
#[derive(Default)]
pub struct Rooms(Mutex<FastMap<Id, Option<Room<ItemStack>>>>);

/// The room of a player's inventory as it is now.
fn room_of(ctx: &Ctx<'_>, player: Uuid) -> Result<Room<ItemStack>> {
    let mut slots = inv::all(ctx, player, inv::SLOTS)?;
    let off_hand = slots.pop();
    slots.truncate(STORAGE);
    Ok(Room::new(slots, off_hand))
}

/// The room the deliveries of this tick share; forgotten in the next, after the pickups.
fn shared_room(engine: &Arc<Engine>, ctx: &Ctx<'_>, player: Uuid, at: &Location) -> Result<Room<ItemStack>> {
    let id = util::id(player);
    let shared = lock(&engine.plans.rooms.0).get_mut(&id).map(Option::take);
    if let Some(Some(room)) = shared {
        return Ok(room);
    }
    let room = room_of(ctx, player)?;
    if shared.is_none() {
        let engine = Arc::clone(engine);
        let owner = Owner::of_block(at.world, util::block_at(at.pos));
        lock(&engine.plans.rooms.0).insert(id, None);
        let later = Arc::clone(&engine);
        let forget = scheduler::run_on(owner, 1, move |_| {
            lock(&later.plans.rooms.0).remove(&id);
            Ok(())
        });
        if let Err(e) = forget {
            lock(&engine.plans.rooms.0).remove(&id);
            return Err(e);
        }
    }
    Ok(room)
}

/// Sends the items to the player; what does not fit stays where it is. While the plugin stops no
/// tick follows, so the items go straight into the inventory.
pub fn to_player(
    engine: &Arc<Engine>,
    ctx: &Ctx<'_>,
    player: Uuid,
    items: Vec<(Waiting, ItemStack)>,
    stopping: bool,
) {
    let there = ctx.entity(player).location().and_then(|to| {
        let room = if stopping { room_of(ctx, player) } else { shared_room(engine, ctx, player, &to) };
        Ok((to, room?))
    });
    let (to, mut room) = match there {
        Ok(there) => there,
        Err(e) => {
            util::failed("telekinesis leaves a drop where it is", &e);
            items.into_iter().for_each(|((item, delay), _)| release(ctx, item, delay));
            return;
        }
    };
    let mut theirs = Vec::new();
    for ((item, delay), stack) in items {
        let fetched = if stopping {
            give(ctx, item, player, &mut room)
        } else if room.take(&stack) {
            lay_at(ctx, item, &to, player).map(|()| {
                theirs.push(item);
                true
            })
        } else {
            Ok(false)
        };
        match fetched {
            Ok(true) => {}
            Ok(false) => release(ctx, item, delay),
            Err(e) => {
                util::failed("telekinesis leaves a drop where it is", &e);
                release(ctx, item, delay);
            }
        }
    }
    // Nothing to give back to once the tick is over.
    if let Some(shared) = lock(&engine.plans.rooms.0).get_mut(&util::id(player))
        && !stopping
    {
        *shared = Some(room);
    }
    if theirs.is_empty() {
        return;
    }
    let id = engine.plans.owned.keep(theirs);
    let engine = Arc::clone(engine);
    let owner = Owner::of_block(to.world, util::block_at(to.pos));
    let later = scheduler::run_on(owner, OWN_TICKS, move |ctx| {
        if let Some(items) = engine.plans.owned.take(id) {
            free(ctx, &items);
        }
        Ok(())
    });
    if let Err(e) = later {
        util::failed("a drop stays its player's", &e);
    }
}

/// Moves an item into the inventory; `false` if it does not fit. What lies in the entity is read
/// anew: nothing but that may be given.
fn give(ctx: &Ctx<'_>, item: Uuid, player: Uuid, room: &mut Room<ItemStack>) -> Result<bool> {
    let stack = ctx.entity(item).slot("contents")?;
    if !room.take(&stack) {
        return Ok(false);
    }
    // Take first, then give.
    ctx.entity(item).remove()?;
    ctx.player(player).give(&stack)?;
    Ok(true)
}

/// Lays an item at the player's feet, for them alone to pick up.
fn lay_at(ctx: &Ctx<'_>, item: Uuid, to: &Location, player: Uuid) -> Result<()> {
    let entity = ctx.entity(item);
    entity.teleport(to)?;
    entity.set_velocity(Vec3 { x: 0.0, y: 0.0, z: 0.0 })?;
    entity.merge_nbt(&format!("{{PickupDelay:0s,Owner:{}}}", int_array(player.hi, player.lo)))
}

/// Lets everybody pick up what is still there.
pub fn free(ctx: &Ctx<'_>, items: &[Uuid]) {
    for &item in items {
        // An array of another length than four names nobody.
        if let Err(e) = ctx.entity(item).merge_nbt("{Owner:[I;]}") {
            util::failed("a drop stays its player's", &e);
        }
    }
}

/// A UUID as entity data holds it.
#[allow(clippy::cast_possible_truncation, reason = "each part is one half of a half")]
fn int_array(hi: u64, lo: u64) -> String {
    let part = |half: u64| ((half >> 32) as u32 as i32, half as u32 as i32);
    let ((a, b), (c, d)) = (part(hi), part(lo));
    format!("[I;{a},{b},{c},{d}]")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uuid_is_four_signed_ints() {
        let text = int_array(0x0000_0001_ffff_ffff, 0x8000_0000_0000_002a);
        assert_eq!(text, "[I;1,-1,-2147483648,42]");
    }
}
