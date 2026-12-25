//! The last word on drops: after every plugin's handlers, SoulEco notes which items are its
//! business and does its part once they are in the world.

use soulshale_plugin::abi::events::spawn_reason;
use soulshale_plugin::event::Event;

use super::*;
use crate::engine::delivery::{self, Delivery, Plan, Source};
use crate::engine::effects::player::give_xp;

/// Gives the experience of a collected drop to its player; returns what still has to drop.
fn collected_experience(ctx: &Ctx<'_>, plan: &Plan, xp: i32) -> i32 {
    let Some(player) = plan.player.filter(|_| plan.collect && xp > 0) else {
        return xp;
    };
    match give_xp(ctx, player, i64::from(xp)) {
        Ok(()) => 0,
        Err(e) => {
            util::failed("the experience of a drop", &e);
            xp
        }
    }
}

pub(super) fn block_settled(
    engine: &Arc<Engine>,
    ctx: &Ctx<'_>,
    e: &mut event::BlockDropEvent<'_>,
) -> Result<()> {
    let Some(plan) = engine.plans.take(Source::block(e.world(), e.pos())) else {
        return Ok(());
    };
    if e.is_cancelled() || plan.is_idle() {
        return Ok(());
    }
    e.set_experience(collected_experience(ctx, &plan, e.experience()));
    let items = if plan.touches_drops() {
        e.entities().iter().map(|&item| delivery::hold(ctx, item)).collect()
    } else {
        Vec::new()
    };
    let (world, pos) = (e.world(), e.pos());
    let delivery = Delivery { plan, world, at: util::center(pos), items };
    let id = engine.plans.blocks.keep(delivery);
    let engine = Arc::clone(engine);
    scheduler::run_on(Owner::of_block(world, pos), 1, move |ctx| {
        if let Some(delivery) = engine.plans.blocks.take(id) {
            delivery::deliver(&engine, ctx, delivery, false);
        }
        Ok(())
    })
    .map(|_| ())
}

pub(super) fn entity_settled(
    engine: &Arc<Engine>,
    ctx: &Ctx<'_>,
    e: &mut event::EntityDropsEvent<'_>,
) -> Result<()> {
    let mob = util::id(e.entity());
    let Some(plan) = engine.plans.take(Source::Mob(mob)) else {
        return Ok(());
    };
    if plan.is_idle() {
        return Ok(());
    }
    e.set_experience(collected_experience(ctx, &plan, e.experience()));
    let (world, at) = (e.world(), ctx.entity(e.entity()).location()?.pos);
    engine.plans.expect(mob, Delivery { plan, world, at, items: Vec::new() });
    let engine = Arc::clone(engine);
    scheduler::run_on(Owner::of_block(world, util::block_at(at)), 1, move |ctx| {
        if let Some(delivery) = engine.plans.collect(mob) {
            delivery::deliver(&engine, ctx, delivery, false);
        }
        Ok(())
    })
    .map(|_| ())
}

/// The items of a mob's death appear right where it died.
pub(super) fn item_spawns(engine: &Engine, ctx: &Ctx<'_>, e: &event::EntitySpawnEvent<'_>) {
    if Key::from_raw(e.kind()) != engine.keys.item || e.reason() != spawn_reason::DEFAULT {
        return;
    }
    let at = e.at();
    if let Some(mob) = engine.plans.waits_at(at.world, at.pos) {
        engine.plans.appeared(mob, delivery::hold(ctx, e.entity()));
    }
}
