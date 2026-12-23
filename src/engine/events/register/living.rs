//! Handlers for brewing, enchanting, health, experience, animals and trades.

use super::*;

/// Movement keys, brewing and enchanting.
pub(super) fn workstations<P: ConcurrentPlugin>(
    load: &mut Load<P, Concurrent>,
    engine: &Arc<Engine>,
    out: &mut Vec<Handler>,
) -> Result<()> {
    use TriggerKind as T;
    let stands = Arc::new(Stands::default());
    let (opened, started, brewed) = (Arc::clone(&stands), Arc::clone(&stands), stands);
    handlers! { engine, load, out;
        on(&[T::Jump]), event::action::PlayerJump, ignore_cancelled() => |e, n, ctx| {
            simple(n, ctx, e.entity(), T::Jump, 1.0, None);
            Ok(())
        };
        on(&[T::ToggleSneak]), event::PlayerToggleSneak, ignore_cancelled() => |e, n, ctx| {
            simple(n, ctx, e.player(), T::ToggleSneak, f64::from(u8::from(e.on())), None);
            Ok(())
        };
        on(&[T::ToggleSprint]), event::PlayerToggleSprint, ignore_cancelled() => |e, n, ctx| {
            simple(n, ctx, e.player(), T::ToggleSprint, f64::from(u8::from(e.on())), None);
            Ok(())
        };
        both(&[T::BrewIngredient], &[Passive::BrewTime]), event::InventoryOpen, nested(), ignore_cancelled() => |e, _n, ctx| {
            if e.has_pos() && e.menu_type() == "minecraft:brewing_stand" {
                opened.used(ctx.entity(e.player()).location()?.world, e.pos(), e.player());
            }
            Ok(())
        };
        both(&[T::BrewIngredient], &[Passive::BrewTime]), event::BrewingStart => |e, n, ctx| {
            let ingredient = lent(e.input().handle()).try_clone()?;
            let player = {
                let mut stands = lock(&started.0);
                let Some(stand) = stands.get_mut(&(World(e.world()), util::spot(e.pos()))) else {
                    return Ok(());
                };
                stand.ingredient = Some(ingredient);
                stand.player
            };
            let time = n.multiplier_at(ctx, e.world(), player, Passive::BrewTime);
            if (time - 1.0).abs() > 1e-6 {
                let ticks = util::round_random(f64::from(e.ticks()) * time.max(0.0)).max(1);
                e.set_ticks(i32::try_from(ticks).unwrap_or(400));
            }
            Ok(())
        };
        on(&[T::BrewIngredient]), event::Brew, ignore_cancelled() => |e, n, ctx| {
            let (player, ingredient) = {
                let mut stands = lock(&brewed.0);
                match stands.get_mut(&(World(e.world()), util::spot(e.pos()))) {
                    Some(stand) => (stand.player, stand.ingredient.take()),
                    None => return Ok(()),
                }
            };
            if let (Some(ingredient), Some(set)) = (ingredient, n.wants(player, T::BrewIngredient.bit())) {
                let potions = e.results().iter().filter(|r| r.handle() != item_stack::EMPTY).count();
                let mut data = TriggerData::new(T::BrewIngredient, e.world(), player).at(util::center(e.pos()));
                data.value = f64::from(u32::try_from(potions).unwrap_or(3));
                n.run(&set, &mut Trigger::new(n, ctx, data).item(ingredient.handle()));
            }
            Ok(())
        };
        both(&[T::EnchantItem], &[Passive::DontConsumeXp, Passive::DontConsumeLapis]), event::EnchantItem, priority(Priority::MONITOR), ignore_cancelled() => |e, n, ctx| {
            enchanted(n, ctx, e)
        };
    }
    Ok(())
}

/// Health, experience and hunger.
pub(super) fn stats<P: ConcurrentPlugin>(
    load: &mut Load<P, Concurrent>,
    engine: &Arc<Engine>,
    out: &mut Vec<Handler>,
) -> Result<()> {
    use TriggerKind as T;
    handlers! { engine, load, out;
        both(&[T::Heal], &[Passive::Regen]), event::EntityRegainHealth, ignore_cancelled() => |e, n, ctx| {
            if Key::from_raw(e.kind()) != n.keys.player {
                return Ok(());
            }
            let before = f64::from(e.amount());
            let mut amount = before * n.multiplier(ctx, e.entity(), Passive::Regen, 0).max(0.0);
            if let Some(set) = n.wants(e.entity(), T::Heal.bit()) {
                let world = ctx.entity(e.entity()).location()?.world;
                let mut t = Trigger::new(n, ctx, TriggerData::new(T::Heal, world, e.entity()).value(amount));
                n.run(&set, &mut t);
                if t.out.cancelled {
                    e.cancel();
                    return Ok(());
                }
                amount = t.out.amount;
            }
            if (amount - before).abs() > 1e-9 {
                #[allow(clippy::cast_possible_truncation, reason = "health is a small number")]
                e.set_amount(amount.clamp(0.0, 1e6) as f32);
            }
            Ok(())
        };
        both(&[T::GainXp], &[Passive::Xp]), event::PlayerExpChange => |e, n, ctx| {
            let before = f64::from(e.amount());
            let mut amount = before;
            if before > 0.0 {
                amount *= n.multiplier(ctx, e.player(), Passive::Xp, 0).max(0.0);
            }
            if let Some(set) = n.wants(e.player(), T::GainXp.bit()) {
                let world = ctx.entity(e.player()).location()?.world;
                let mut t = Trigger::new(n, ctx, TriggerData::new(T::GainXp, world, e.player()).value(amount));
                n.run(&set, &mut t);
                amount = if t.out.cancelled { 0.0 } else { t.out.amount };
            }
            if (amount - before).abs() > 1e-9 {
                e.set_amount(i32::try_from(util::round_random(amount)).unwrap_or(0));
            }
            Ok(())
        };
        on(&[T::LevelUpXp]), event::PlayerLevelChange => |e, n, ctx| {
            if e.new_level() > e.old_level() {
                simple(n, ctx, e.player(), T::LevelUpXp, f64::from(e.new_level()), None);
            }
            Ok(())
        };
        passives(&[Passive::Hunger]), event::EntityExhaustion, ignore_cancelled() => |e, n, ctx| {
            let factor = n.multiplier(ctx, e.player(), Passive::Hunger, 0);
            if (factor - 1.0).abs() > 1e-6 {
                #[allow(clippy::cast_possible_truncation, reason = "exhaustion is at most 40")]
                e.set_amount((f64::from(e.amount()) * factor.max(0.0)) as f32);
            }
            Ok(())
        };
        passives(&[Passive::Food]), event::PlayerFoodLevelChange, ignore_cancelled() => |e, n, ctx| {
            if e.item().handle() != item_stack::EMPTY {
                let factor = n.multiplier(ctx, e.player(), Passive::Food, 0).max(0.0);
                let now = i32::try_from(ctx.player(e.player()).food()?).unwrap_or(20);
                let gain = util::round_random(f64::from(e.food_level() - now) * factor);
                e.set_food_level(now + i32::try_from(gain).unwrap_or(0));
            }
            Ok(())
        };
        passives(&[Passive::ElytraBoostSave]), event::action::ElytraBoost, ignore_cancelled() => |e, n, ctx| {
            if util::roll(n.total(ctx, e.entity(), Passive::ElytraBoostSave, 0)) {
                e.set_flags(e.flags() & !1);
            }
            Ok(())
        };
    }
    Ok(())
}

/// Animals, items and trades.
pub(super) fn animals<P: ConcurrentPlugin>(
    load: &mut Load<P, Concurrent>,
    engine: &Arc<Engine>,
    out: &mut Vec<Handler>,
) -> Result<()> {
    use TriggerKind as T;
    handlers! { engine, load, out;
        on(&[T::Shear]), event::action::ShearEntity, ignore_cancelled() => |e, n, ctx| {
            with_victim(n, ctx, e.other(), T::Shear, 1.0, e.entity());
            Ok(())
        };
        on(&[T::Tame]), event::EntityTame, ignore_cancelled() => |e, n, ctx| {
            with_victim(n, ctx, e.owner(), T::Tame, 1.0, e.entity());
            Ok(())
        };
        on(&[T::Breed]), event::EntityBreed, ignore_cancelled() => |e, n, ctx| {
            with_victim(n, ctx, e.breeder(), T::Breed, 1.0, e.mother());
            Ok(())
        };
        on(&[T::PickUpItem]), event::EntityPickupItem, ignore_cancelled() => |e, n, ctx| {
            simple(n, ctx, e.entity(), T::PickUpItem, f64::from(e.count()), Some(e.item()));
            Ok(())
        };
        on(&[T::DropItem]), event::PlayerDropItem, ignore_cancelled() => |e, n, ctx| {
            let count = lent(e.item().handle()).count().unwrap_or(1);
            simple(n, ctx, e.player(), T::DropItem, f64::from(count), Some(e.item()));
            Ok(())
        };
        on(&[T::SwapHands]), event::PlayerSwapHands, ignore_cancelled() => |e, n, ctx| {
            simple(n, ctx, e.player(), T::SwapHands, 1.0, None);
            Ok(())
        };
        on(&[T::Craft]), event::CraftItem, priority(Priority::MONITOR), ignore_cancelled() => |e, n, ctx| {
            let count = lent(e.result().handle()).count().unwrap_or(1);
            simple(n, ctx, e.player(), T::Craft, f64::from(count), Some(e.result()));
            Ok(())
        };
        on(&[T::Smelt]), event::FurnaceExtract => |e, n, ctx| {
            let count = lent(e.item().handle()).count().unwrap_or(1);
            simple(n, ctx, e.player(), T::Smelt, f64::from(count), Some(e.item()));
            Ok(())
        };
        on(&[T::Trade]), event::PlayerTrade, priority(Priority::MONITOR), ignore_cancelled() => |e, n, ctx| {
            with_victim(n, ctx, e.player(), T::Trade, 1.0, e.merchant());
            Ok(())
        };
    }
    Ok(())
}
