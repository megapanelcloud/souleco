//! What players do.

use super::*;

pub(super) fn shoot_bow(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &mut event::ShootBowEvent<'_>) -> Result<()> {
    let player = e.shooter();
    let Some(state) = engine.player(player) else {
        return Ok(());
    };
    let faster = engine.total(ctx, player, Passive::RapidBows, 0).clamp(0.0, 95.0);
    if faster > 0.0 && e.force() < 1.0 && lent(e.bow().handle()).kind()? == engine.keys.bow {
        // The game turns the time drawn x (in seconds) into (x² + 2x) / 3.
        let force = |x: f64| ((x * x + 2.0 * x) / 3.0).min(1.0);
        let drawn = (1.0 + 3.0 * f64::from(e.force())).sqrt() - 1.0;
        // A full draw shoots at 3 blocks per tick.
        let speed = 3.0 * force(drawn / (1.0 - faster / 100.0));
        let at = ctx.entity(player).location()?;
        let look = util::direction(at.yaw, at.pitch);
        let velocity = Vec3 { x: look.x * speed, y: look.y * speed, z: look.z * speed };
        ctx.entity(e.projectile()).set_velocity(velocity)?;
    }
    if let Some(set) = engine.wants(player, TriggerKind::ShootBow.bit()) {
        let world = ctx.entity(player).location()?.world;
        let mut data = TriggerData::new(TriggerKind::ShootBow, world, state.uuid).value(f64::from(e.force()));
        data.projectile = some(e.projectile());
        let mut t = Trigger::new(engine, ctx, data).item(e.bow().handle());
        engine.run(&set, &mut t);
        if t.out.cancelled {
            e.cancel();
        }
    }
    Ok(())
}

pub(super) fn clicked(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &mut event::InteractEvent<'_>) {
    const CLICKS: TriggerMask = TriggerKind::AltClick.bit() | TriggerKind::ClickBlock.bit();
    let on_block = match e.action() {
        interact::USE_ON_BLOCK => true,
        interact::USE_ITEM => false,
        _ => return,
    };
    let Some(set) = engine.wants(e.player(), CLICKS) else {
        return;
    };
    // One click arrives for each hand, and for the block and then the item.
    let Some(state) = engine.player(e.player()) else {
        return;
    };
    let now = Instant::now();
    if lock(&state.clicked).replace(now).is_some_and(|at| now.duration_since(at) < Duration::from_millis(40))
    {
        return;
    }
    let mut data = TriggerData::new(TriggerKind::AltClick, e.world(), e.player());
    if on_block {
        data = data.block(e.pos(), BlockState(e.state()));
    }
    let mut t = Trigger::new(engine, ctx, data).item(e.item().handle());
    engine.run(&set, &mut t);
    // A click on a block another plugin forbade runs nothing on that block.
    if on_block && !e.is_cancelled() {
        t.data.kind = TriggerKind::ClickBlock;
        engine.run(&set, &mut t);
    }
    if t.out.cancelled {
        e.cancel();
    }
}

pub(super) fn fish(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &mut event::FishEvent<'_>) -> Result<()> {
    let player = e.player();
    let kind = match e.state() {
        fish_state::FISHING => {
            let faster = engine.multiplier(ctx, player, Passive::ReelSpeed, 0);
            if faster > 0.0 && (faster - 1.0).abs() > 1e-6 {
                // The hook joins the world after the event.
                scheduler::run_on(Owner::of_entity(player), 1, move |ctx| {
                    let Some(hook) = ctx.player(player).fishing()? else {
                        return Ok(());
                    };
                    let hook = ctx.entity(hook);
                    let less = |ticks: i64| {
                        #[allow(clippy::cast_precision_loss, reason = "a few hundred")]
                        let ticks = ticks as f64 / faster;
                        util::round_random(ticks).max(1)
                    };
                    let (min, max) = (less(hook.hook_min_wait()?), less(hook.hook_max_wait()?));
                    hook.set_hook_min_wait(min)?;
                    hook.set_hook_max_wait(max.max(min))
                })?;
            }
            return Ok(());
        }
        fish_state::CAUGHT_FISH => TriggerKind::CatchFish,
        fish_state::CAUGHT_ENTITY => TriggerKind::CatchEntity,
        _ => return Ok(()),
    };
    let Some(set) = engine.wants(player, kind.bit()) else {
        return Ok(());
    };
    let world = ctx.entity(player).location()?.world;
    let caught = some(e.caught());
    let caught_kind = caught.and_then(|c| ctx.entity(c).kind().ok());
    let is_fish = kind == TriggerKind::CatchFish;
    let mut data = TriggerData::new(kind, world, player);
    if is_fish {
        data.value = f64::from(e.experience());
    } else {
        data = data.victim(caught, caught_kind);
    }
    let mut t = Trigger::new(engine, ctx, data).item(e.item().handle());
    engine.run(&set, &mut t);
    if t.out.cancelled {
        e.cancel();
    } else if is_fish {
        e.set_experience(i32::try_from(util::round_random(t.out.amount)).unwrap_or(0));
    }
    Ok(())
}

pub(super) fn item_damage(
    engine: &Arc<Engine>,
    ctx: &Ctx<'_>,
    e: &mut event::ItemDamageEvent<'_>,
) -> Result<()> {
    if Key::from_raw(e.kind()) != engine.keys.player {
        return Ok(());
    }
    let player = e.entity();
    let before = f64::from(e.damage());
    let mut amount = before * engine.multiplier(ctx, player, Passive::Durability, 0).max(0.0);
    if let Some(set) = engine.wants(player, TriggerKind::DamageItem.bit()) {
        let world = ctx.entity(player).location()?.world;
        let data = TriggerData::new(TriggerKind::DamageItem, world, player).value(amount);
        let mut t = Trigger::new(engine, ctx, data).item(e.item().handle());
        engine.run(&set, &mut t);
        if t.out.cancelled {
            e.cancel();
            return Ok(());
        }
        amount = t.out.amount;
    }
    if (amount - before).abs() > 1e-9 {
        e.set_damage(i32::try_from(util::round_random(amount.max(0.0))).unwrap_or(0));
    }
    Ok(())
}

pub(super) fn potion_effect(
    engine: &Arc<Engine>,
    ctx: &Ctx<'_>,
    e: &mut event::PotionEffectEvent<'_>,
) -> Result<()> {
    if Key::from_raw(e.kind()) != engine.keys.player
        || !matches!(e.action(), effect_action::ADDED | effect_action::CHANGED)
    {
        return Ok(());
    }
    let player = e.entity();
    let effect = Key::from_raw(e.effect());
    if let Some(set) = engine.wants(player, TriggerKind::PotionEffect.bit()) {
        let world = ctx.entity(player).location()?.world;
        let level = f64::from(e.new_amplifier()) + 1.0;
        let mut data = TriggerData::new(TriggerKind::PotionEffect, world, player).value(level);
        data.effect = Some(effect);
        let mut t = Trigger::new(engine, ctx, data);
        engine.run(&set, &mut t);
        if t.out.cancelled {
            e.cancel();
            return Ok(());
        }
    }
    if e.cause() == effect_cause::POTION_DRINK && e.new_duration() > 0 {
        let longer = engine.multiplier(ctx, player, Passive::PotionDuration, 0);
        if (longer - 1.0).abs() > 1e-6 {
            let ticks = util::round_random(f64::from(e.new_duration()) * longer.max(0.0));
            let ticks = i32::try_from(ticks).unwrap_or(i32::MAX);
            let (amplifier, flags) = (e.new_amplifier(), e.new_flags());
            // The event cannot change the duration: put the longer effect over it afterwards.
            scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                ctx.entity(player).add_effect(effect, ticks, amplifier, flags)
            })?;
        }
    }
    Ok(())
}

pub(super) fn moved(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &event::PlayersMovedEvent<'_>) {
    for m in e.moves() {
        let distance = util::distance(m.from, m.to);
        // Looking around is no move; more than this in one tick is no walk.
        if !(1e-4..16.0).contains(&distance) {
            continue;
        }
        let Some(set) = engine.wants(m.player, TriggerKind::Move.bit()) else {
            continue;
        };
        let Some(state) = engine.player(m.player) else {
            continue;
        };
        let gone = {
            let mut gone = lock(&state.moved);
            *gone += distance;
            if *gone < 1.0 {
                continue;
            }
            std::mem::take(&mut *gone)
        };
        let data = TriggerData::new(TriggerKind::Move, e.world(), m.player).value(gone);
        engine.run(&set, &mut Trigger::new(engine, ctx, data));
    }
}

/// Fires a trigger that carries nothing but the player, a value and perhaps an item. Returns
/// whether an effect cancelled the event.
pub(super) fn simple(
    engine: &Arc<Engine>,
    ctx: &Ctx<'_>,
    player: Uuid,
    kind: TriggerKind,
    value: f64,
    item: Option<ItemRef<'_>>,
) -> bool {
    let Some(set) = engine.wants(player, kind.bit()) else {
        return false;
    };
    let Ok(at) = ctx.entity(player).location() else {
        return false;
    };
    let mut t = Trigger::new(engine, ctx, TriggerData::new(kind, at.world, player).value(value));
    if let Some(item) = item {
        t = t.item(item.handle());
    }
    engine.run(&set, &mut t);
    t.out.cancelled
}

/// The same with another entity.
pub(super) fn with_victim(
    engine: &Arc<Engine>,
    ctx: &Ctx<'_>,
    player: Uuid,
    kind: TriggerKind,
    value: f64,
    victim: Uuid,
) -> bool {
    let Some(set) = engine.wants(player, kind.bit()) else {
        return false;
    };
    let Ok(at) = ctx.entity(player).location() else {
        return false;
    };
    let victim = some(victim);
    let victim_kind = victim.and_then(|v| ctx.entity(v).kind().ok());
    let data = TriggerData::new(kind, at.world, player).value(value).victim(victim, victim_kind);
    let mut t = Trigger::new(engine, ctx, data);
    engine.run(&set, &mut t);
    t.out.cancelled
}

pub(super) fn enchanted(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &event::EnchantEvent<'_>) -> Result<()> {
    let player = e.player();
    simple(engine, ctx, player, TriggerKind::EnchantItem, f64::from(e.cost()), Some(e.item()));
    let free_levels = util::roll(engine.total(ctx, player, Passive::DontConsumeXp, 0));
    let free_lapis = util::roll(engine.total(ctx, player, Passive::DontConsumeLapis, 0));
    if !free_levels && !free_lapis {
        return Ok(());
    }
    // The table takes its price after the event, one to three levels and as many lapis lazuli. Its
    // slots cannot be read before.
    let levels = ctx.player(player).xp_level()?;
    scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
        let p = ctx.player(player);
        let spent = levels - p.xp_level()?;
        // Nothing is taken in creative mode.
        let Some(spent) = u32::try_from(spent).ok().filter(|n| (1..=3).contains(n)) else {
            return Ok(());
        };
        if free_levels {
            p.set_xp_level(levels)?;
        }
        if free_lapis {
            let lapis = ItemStack::of(LAPIS, 1)?;
            let left = p.menu_slot(1)?;
            if !left.is_empty() && left.same(&lapis)? {
                left.set_count(left.count()? + spent)?;
                p.set_menu_slot(1, &left)?;
            } else {
                lapis.set_count(spent)?;
                p.give(&lapis)?;
            }
        }
        Ok(())
    })
    .map(|_| ())
}

/// The slot of the inventory behind a slot of the player's own menu.
pub(super) fn inventory_slot(menu_slot: i32) -> Option<u8> {
    u8::try_from(match menu_slot {
        36..=44 => menu_slot - 36,
        9..=35 => menu_slot,
        5..=8 => 39 - (menu_slot - 5),
        45 => 40,
        _ => return None,
    })
    .ok()
}

pub(super) fn slot_changed(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &event::SlotChangeEvent<'_>) {
    if let Some(slot) = inventory_slot(e.slot()) {
        engine.refresh_slot(ctx, e.player(), Slot::Inventory(slot));
    }
}
