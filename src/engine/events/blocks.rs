//! Breaking blocks and what drops.

use super::*;
use crate::engine::delivery::{Held, Source};
use crate::engine::held;

/// The way a piston moves blocks.
pub(super) fn face_step(facing: u32, extending: bool) -> (i32, i32, i32) {
    let (x, y, z) = match facing {
        face::DOWN => (0, -1, 0),
        face::UP => (0, 1, 0),
        face::NORTH => (0, 0, -1),
        face::SOUTH => (0, 0, 1),
        face::WEST => (-1, 0, 0),
        _ => (1, 0, 0),
    };
    if extending { (x, y, z) } else { (-x, -y, -z) }
}

/// Copies of the drops of an event.
pub(super) fn copies(drops: &[ItemRef<'_>]) -> Vec<ItemStack> {
    drops.iter().filter_map(|d| lent(d.handle()).try_clone().ok()).collect()
}

pub(super) fn count_of(drops: &[ItemStack]) -> f64 {
    drops.iter().filter_map(|d| d.count().ok()).map(f64::from).sum()
}

/// Blocks that fall along when the lowest one breaks.
pub(super) fn cascade(
    ctx: &Ctx<'_>,
    world: WorldHandle,
    pos: BlockPos,
    state: BlockState,
    falls: &[Key],
) -> u32 {
    let Some(kind) = state.kind().ok().filter(|k| falls.contains(k)) else {
        return 0;
    };
    let world = ctx.world(world);
    let mut count = 0;
    while count < 64 {
        let above = BlockPos { y: pos.y + 1 + count, ..pos };
        if !world.block(above).and_then(BlockState::kind).is_ok_and(|k| k == kind) {
            break;
        }
        count += 1;
    }
    count.unsigned_abs()
}

pub(super) fn block_break(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &mut event::PlayerBlockEvent<'_>) {
    const WANTED: TriggerMask = TriggerKind::MineBlock.bit() | TriggerKind::MineBlockCascade.bit();
    let (player, pos, state) = (e.player(), e.pos(), BlockState(e.state()));
    let Some(set) = engine.wants(player, WANTED) else {
        return;
    };
    let mut data = TriggerData::new(TriggerKind::MineBlock, e.world(), player).block(pos, state);
    data.synthetic = engine.player(player).is_some_and(|p| p.is_synthetic(pos));
    let mut t = Trigger::new(engine, ctx, data).item(e.item().handle());
    engine.run(&set, &mut t);
    if t.out.cancelled {
        e.cancel();
        return;
    }
    if set.mask & TriggerKind::MineBlockCascade.bit() != 0 {
        let count = cascade(ctx, e.world(), pos, state, &engine.keys.falling);
        if count > 0 {
            t.data.kind = TriggerKind::MineBlockCascade;
            t.data.value = f64::from(count);
            engine.run(&set, &mut t);
        }
    }
}

/// Runs the effects of a broken block's drops and plans what becomes of them.
pub(super) fn block_drop(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &mut event::BlockDropEvent<'_>) {
    let Some(state) = some(e.player()).and_then(|p| engine.player(p)) else {
        return;
    };
    let synthetic = state.is_synthetic(e.pos());
    if synthetic {
        state.finish_break(e.pos());
    }
    let Some(set) = engine.wants(state.uuid, TriggerKind::BlockItemDrop.bit()) else {
        return;
    };
    let source = Source::block(e.world(), e.pos());
    let mut drops = copies(&e.drops());
    if drops.is_empty() && e.experience() == 0 && !engine.plans.has(source) {
        return;
    }
    // What a block with a block entity drops may be what somebody put into it.
    let held = !e.block_entity().is_empty();
    if held {
        drops.clear();
    }
    let mut data = TriggerData::new(TriggerKind::BlockItemDrop, e.world(), state.uuid)
        .block(e.pos(), BlockState(e.state()))
        .value(count_of(&drops));
    data.synthetic = synthetic;
    let hand = inv::get(ctx, state.uuid, Slot::MainHand).ok();
    let mut t =
        Trigger::new(engine, ctx, data).item(hand.as_ref().map_or(item_stack::EMPTY, ItemStack::handle));
    t.out.drops = drops;
    t.out.xp = f64::from(e.experience());
    engine.run(&set, &mut t);
    if t.out.cancelled {
        e.cancel();
        return;
    }
    engine.plans.plan(source, |plan| {
        plan.player = Some(state.uuid);
        plan.ops = std::mem::take(&mut t.out.ops);
        plan.collect = t.out.collect;
        if held {
            plan.held = Held::All;
        }
    });
    e.set_experience(i32::try_from(util::round_random(t.out.xp)).unwrap_or(0));
}

/// Reads what a mob carries while it still does.
pub(super) fn entity_dies(engine: &Engine, ctx: &Ctx<'_>, e: &event::EntityDeathEvent<'_>) {
    let Some(killer) = some(e.killer()).filter(|k| !util::is(*k, e.entity())) else {
        return;
    };
    let kind = Key::from_raw(e.kind());
    if kind != engine.keys.player && engine.wants(killer, TriggerKind::EntityItemDrop.bit()).is_some() {
        engine.dying.remember(ctx, e.entity(), kind);
    }
}

pub(super) fn entity_drops(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &mut event::EntityDropsEvent<'_>) {
    let carried = engine.dying.take(e.entity());
    let Some(killer) = some(e.killer()).filter(|k| !util::is(*k, e.entity())) else {
        return;
    };
    let Some(set) = engine.wants(killer, TriggerKind::EntityItemDrop.bit()) else {
        return;
    };
    let kind = Key::from_raw(e.kind());
    if kind == engine.keys.player {
        return;
    }
    let (drops, _) = held::split(copies(&e.drops()), carried.as_ref());
    let data = TriggerData::new(TriggerKind::EntityItemDrop, e.world(), killer)
        .victim(Some(e.entity()), Some(kind))
        .value(count_of(&drops));
    let mut t = Trigger::new(engine, ctx, data);
    t.out.drops = drops;
    t.out.xp = f64::from(e.experience());
    engine.run(&set, &mut t);
    engine.plans.plan(Source::Mob(util::id(e.entity())), |plan| {
        plan.player = Some(killer);
        plan.ops = std::mem::take(&mut t.out.ops);
        plan.collect = t.out.collect && !t.out.cancelled;
        plan.cancelled = t.out.cancelled;
        plan.held = carried.map_or(Held::All, Held::Carried);
    });
    e.set_experience(i32::try_from(util::round_random(t.out.xp)).unwrap_or(0));
}
