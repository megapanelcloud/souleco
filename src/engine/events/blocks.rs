//! Breaking blocks and what drops.

use super::*;
use crate::engine::effects::player::give_xp;
use crate::engine::held;
use crate::engine::trigger::Outcome;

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

/// All drops of a trigger, as the event takes them.
fn handles(out: &Outcome) -> Vec<soulshale_plugin::abi::ItemStack> {
    out.drops.iter().chain(&out.held).map(ItemStack::handle).collect()
}

pub(super) fn count_of(drops: &[ItemStack]) -> f64 {
    drops.iter().filter_map(|d| d.count().ok()).map(f64::from).sum()
}

/// Hands the drops and experience of a trigger to its player, for telekinesis. What does not fit
/// lands at their feet.
fn collect(t: &mut Trigger<'_>) {
    let player = t.ctx.player(t.data.player);
    let give = |stack: &ItemStack| {
        let given = player.give(stack);
        if let Err(e) = &given {
            soulshale_plugin::warn!("telekinesis leaves a drop where it is: {e}");
        }
        given.is_ok()
    };
    t.out.drops = not_given(std::mem::take(&mut t.out.drops), |s| s.is_empty() || give(s));
    t.out.held = not_given(std::mem::take(&mut t.out.held), |s| s.is_empty() || give(s));
    t.out.drops_changed = true;
    let xp = util::round_random(t.out.xp);
    if xp > 0 {
        match give_xp(t.ctx, t.data.player, xp) {
            Ok(()) => t.out.xp = 0.0,
            Err(e) => util::failed("the experience of a drop", &e),
        }
    }
}

/// What stays a drop because it was not handed over.
fn not_given<T>(mut drops: Vec<T>, mut given: impl FnMut(&T) -> bool) -> Vec<T> {
    drops.retain(|drop| !given(drop));
    drops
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
    let mut drops = copies(&e.drops());
    if drops.is_empty() && e.experience() == 0 {
        return;
    }
    // What a block with a block entity drops may be what somebody put into it.
    let held = if e.block_entity().is_empty() { Vec::new() } else { std::mem::take(&mut drops) };
    let mut data = TriggerData::new(TriggerKind::BlockItemDrop, e.world(), state.uuid)
        .block(e.pos(), BlockState(e.state()))
        .value(count_of(&drops));
    data.synthetic = synthetic;
    let hand = inv::get(ctx, state.uuid, Slot::MainHand).ok();
    let mut t =
        Trigger::new(engine, ctx, data).item(hand.as_ref().map_or(item_stack::EMPTY, ItemStack::handle));
    t.out.drops = drops;
    t.out.held = held;
    t.out.xp = f64::from(e.experience());
    engine.run(&set, &mut t);
    if t.out.cancelled {
        e.cancel();
        return;
    }
    if t.out.collect {
        collect(&mut t);
    }
    if t.out.drops_changed {
        e.set_drops(&handles(&t.out));
    }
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
    let (drops, held) = held::split(copies(&e.drops()), carried.as_ref());
    let data = TriggerData::new(TriggerKind::EntityItemDrop, e.world(), killer)
        .victim(Some(e.entity()), Some(kind))
        .value(count_of(&drops));
    let mut t = Trigger::new(engine, ctx, data);
    t.out.drops = drops;
    t.out.held = held;
    t.out.xp = f64::from(e.experience());
    engine.run(&set, &mut t);
    if t.out.collect && !t.out.cancelled {
        collect(&mut t);
    }
    if t.out.drops_changed || t.out.cancelled {
        if t.out.cancelled {
            t.out.drops.clear();
            t.out.held.clear();
        }
        e.set_drops(&handles(&t.out));
    }
    e.set_experience(i32::try_from(util::round_random(t.out.xp)).unwrap_or(0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cannot_be_handed_over_still_drops() {
        assert_eq!(not_given(vec![1, 2, 3], |n| *n != 2), [2]);
    }
}
