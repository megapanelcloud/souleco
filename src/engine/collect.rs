//! Telekinesis: the items move to the player, who picks them up like any other item. For a moment
//! nobody else can, or whoever stands close and joined first would get them all.

use std::sync::Arc;

use soulshale_plugin::abi::Uuid;
use soulshale_plugin::prelude::*;

use crate::core::{inv, util};
use crate::engine::Engine;
use crate::engine::delivery::{Waiting, release};
use crate::engine::room::Room;

/// How long a fetched item belongs to its player. What is still there then, because the inventory
/// filled up or another plugin forbids the pickup, is for everybody.
const OWN_TICKS: u64 = 40;
/// The slots that take any item: hotbar and the rows above.
const STORAGE: usize = 36;

/// Sends the items to the player; what does not fit stays where it is. While the plugin stops no
/// tick follows, so the items go straight into the inventory.
pub fn to_player(engine: &Arc<Engine>, ctx: &Ctx<'_>, player: Uuid, items: Vec<Waiting>, stopping: bool) {
    let there = ctx.entity(player).location();
    let there = there.and_then(|to| Ok((to, inv::all(ctx, player, inv::SLOTS)?)));
    let (to, mut slots) = match there {
        Ok(there) => there,
        Err(e) => {
            util::failed("telekinesis leaves a drop where it is", &e);
            items.into_iter().for_each(|(item, delay)| release(ctx, item, delay));
            return;
        }
    };
    let off_hand = slots.pop();
    slots.truncate(STORAGE);
    let mut room = Room::new(slots, off_hand);
    let mut theirs = Vec::new();
    for (item, delay) in items {
        let fetched = ctx.entity(item).slot("contents").and_then(|stack| {
            if !room.take(&stack) {
                return Ok(false);
            }
            if stopping {
                // Take first, then give.
                ctx.entity(item).remove()?;
                ctx.player(player).give(&stack)?;
            } else {
                lay_at(ctx, item, &to, player)?;
                theirs.push(item);
            }
            Ok(true)
        });
        match fetched {
            Ok(true) => {}
            Ok(false) => release(ctx, item, delay),
            Err(e) => {
                util::failed("telekinesis leaves a drop where it is", &e);
                release(ctx, item, delay);
            }
        }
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
