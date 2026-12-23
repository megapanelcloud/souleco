//! Breaking blocks as the player, a limited number per tick.
//!
//! Blocks are broken with the player's tool, so protection plugins, drops, experience, durability
//! and statistics all work as if the player had mined them. The breaks are marked as the plugin's
//! own, so that they do not start another vein or radius.

use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Action, abi};

use crate::core::inv;
use crate::engine::Engine;
use crate::engine::effects::after_event;
use crate::engine::trigger::{Slot, Trigger};

/// The most blocks broken for a player in one tick. Each one raises the events of all plugins.
const MAX_PER_TICK: usize = 256;

/// The blocks of one effect that are still to break, with what they were when it chose them.
struct Breaking {
    player: Uuid,
    world: WorldHandle,
    /// The selected hotbar slot and the item in it.
    tool: (i64, Key),
    blocks: Vec<(BlockPos, Key)>,
}

fn tool(ctx: &Ctx<'_>, player: Uuid) -> Result<(i64, Key)> {
    let held = inv::get(ctx, player, Slot::MainHand)?;
    let kind = if held.is_empty() { Key::NONE } else { held.kind()? };
    Ok((ctx.player(player).selected_slot()?, kind))
}

fn block_kind(ctx: &Ctx<'_>, world: WorldHandle, pos: BlockPos) -> Result<Key> {
    ctx.world(world).block(pos).and_then(soulshale_plugin::BlockState::kind)
}

/// Takes what one tick breaks off the front.
fn next_batch<T>(blocks: &mut Vec<T>) -> Vec<T> {
    let rest = blocks.split_off(blocks.len().min(MAX_PER_TICK));
    std::mem::replace(blocks, rest)
}

/// Breaks blocks as the player from their next tick, once the current break is over.
pub(super) fn break_all(t: &Trigger<'_>, blocks: Vec<BlockPos>) -> Result<bool> {
    if blocks.is_empty() || t.engine.player(t.data.player).is_none() {
        return Ok(false);
    }
    let world = t.data.world;
    let blocks = blocks.into_iter().map(|p| Ok((p, block_kind(t.ctx, world, p)?))).collect::<Result<_>>()?;
    let job = Breaking { player: t.data.player, world, tool: tool(t.ctx, t.data.player)?, blocks };
    after_event(t, job.player, 0, move |engine, ctx| job.step(engine, ctx))
}

impl Breaking {
    /// Breaks the next blocks. Stops when the player left, died, changed the world or the tool.
    fn step(mut self, engine: &Arc<Engine>, ctx: &Ctx<'_>) -> Result<()> {
        let Some(state) = engine.player(self.player) else {
            return Ok(());
        };
        let entity = ctx.entity(self.player);
        if entity.health()? <= 0.0
            || World(entity.location()?.world) != World(self.world)
            || tool(ctx, self.player)? != self.tool
        {
            return Ok(());
        }
        let batch = next_batch(&mut self.blocks);
        state.expect_breaks(batch.iter().map(|b| b.0));
        for (pos, kind) in batch {
            // One that was replaced meanwhile is left alone.
            if block_kind(ctx, self.world, pos)? == kind {
                entity.act(&Action::new(abi::entities::entity_action::BREAK_BLOCK).pos(pos))?;
            }
        }
        if !self.blocks.is_empty() {
            let engine = Arc::clone(engine);
            scheduler::run_on(Owner::of_entity(self.player), 1, move |ctx| self.step(&engine, ctx))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tick_takes_a_limited_number() {
        let mut blocks: Vec<_> = (0..728).collect();
        let sizes: Vec<_> =
            std::iter::from_fn(|| Some(next_batch(&mut blocks).len()).filter(|n| *n > 0)).collect();
        assert_eq!(sizes, [256, 256, 216]);
        assert!(blocks.is_empty());
    }
}
