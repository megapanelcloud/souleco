//! Registering the handlers.

use super::*;

mod living;

use living::{animals, stats, workstations};

const ALWAYS: Needs =
    Needs { triggers: 0, passives: 0, equipment: false, inventory: false, placed: false, always: true };

fn passives(kinds: &[Passive]) -> Needs {
    Needs { passives: kinds.iter().fold(0, |m, k| m | passive(*k)), ..Needs::default() }
}

fn both(triggers: &[TriggerKind], passive: &[Passive]) -> Needs {
    Needs { passives: passives(passive).passives, ..on(triggers) }
}

/// Registers every handler, all at rest until [`Engine::arm`].
pub fn register<P: ConcurrentPlugin>(load: &mut Load<P, Concurrent>, engine: &Arc<Engine>) -> Result<()> {
    let mut out: Vec<Handler> = Vec::new();
    players(load, engine, &mut out)?;
    combat(load, engine, &mut out)?;
    blocks(load, engine, &mut out)?;
    uses(load, engine, &mut out)?;
    items(load, engine, &mut out)?;
    workstations(load, engine, &mut out)?;
    stats(load, engine, &mut out)?;
    animals(load, engine, &mut out)?;
    lock(&engine.handlers).extend(out);
    Ok(())
}

/// Joining, leaving and the items a player has.
fn players<P: ConcurrentPlugin>(
    load: &mut Load<P, Concurrent>,
    engine: &Arc<Engine>,
    out: &mut Vec<Handler>,
) -> Result<()> {
    use TriggerKind as T;
    handlers! { engine, load, out;
        ALWAYS, event::PlayerJoin, priority(Priority::LOW) => |e, n, ctx| {
            n.join(ctx, e.player());
            return_items(ctx, e.player())?;
            simple(n, ctx, e.player(), T::Join, 1.0, None);
            Ok(())
        };
        ALWAYS, event::PlayerLeave, priority(Priority::HIGHEST) => |e, n, ctx| {
            n.leave(ctx, e.player());
            Ok(())
        };
        ALWAYS, event::PlayerRespawn => |e, n, ctx| {
            if let Some(state) = n.player(e.player()) {
                state.reborn();
            }
            return_items(ctx, e.player())?;
            n.respawned(ctx, e.player());
            simple(n, ctx, e.player(), T::Respawn, 1.0, None);
            Ok(())
        };
        ALWAYS, event::PlayerChangeWorld => |e, n, ctx| {
            n.refresh_all(ctx, e.player());
            simple(n, ctx, e.player(), T::ChangeWorld, 1.0, None);
            Ok(())
        };
        Needs { equipment: true, ..Needs::default() }, event::EquipmentChange => |e, n, ctx| {
            if Key::from_raw(e.kind()) == n.keys.player {
                for change in e.changes() {
                    if let Some(slot) = Slot::EQUIPMENT.get(change.slot as usize) {
                        n.refresh_slot(ctx, e.entity(), *slot);
                    }
                }
            }
            Ok(())
        };
        // Nested: an item one of our own calls gives is reported while that call runs.
        Needs { inventory: true, ..Needs::default() }, event::InventorySlotChange, nested() => |e, n, ctx| {
            slot_changed(n, ctx, e);
            Ok(())
        };
    }
    Ok(())
}

/// Fighting and dying.
fn combat<P: ConcurrentPlugin>(
    load: &mut Load<P, Concurrent>,
    engine: &Arc<Engine>,
    out: &mut Vec<Handler>,
) -> Result<()> {
    use TriggerKind as T;
    handlers! { engine, load, out;
        on(&[T::MeleeAttack, T::BowAttack, T::TridentAttack, T::Headshot, T::TakeDamage, T::TakeEntityDamage, T::ShieldBlock]),
        event::EntityDamage, priority(Priority::HIGH), ignore_cancelled() => |e, n, ctx| {
            damage(n, ctx, e);
            Ok(())
        };
        on(&[T::Kill]), event::EntityDeath, nested(), priority(Priority::MONITOR), ignore_cancelled() => |e, n, ctx| {
            let killer = some(e.killer()).filter(|k| !util::is(*k, e.entity()));
            if let Some(killer) = killer.filter(|k| n.wants(*k, T::Kill.bit()).is_some()) {
                let health = ctx.entity(e.entity()).max_health().unwrap_or(1.0);
                with_victim(n, ctx, killer, T::Kill, health, e.entity());
            }
            Ok(())
        };
        both(&[T::Death, T::Kill], &[Passive::KeepItem]), event::PlayerDeath, nested(), priority(Priority::HIGH) => |e, n, ctx| {
            died(n, ctx, e)
        };
        on(&[T::EntityItemDrop]), event::EntityDeath, nested(), priority(Priority::LOWEST) => |e, n, ctx| {
            entity_dies(n, ctx, e);
            Ok(())
        };
        on(&[T::EntityItemDrop]), event::EntityDrops, nested(), priority(Priority::HIGH) => |e, n, ctx| {
            entity_drops(n, ctx, e);
            Ok(())
        };
        // Always: custom loot needs it even where no effect does.
        ALWAYS, event::EntityDrops, nested(), priority(Priority::MONITOR) => |e, n, ctx| {
            entity_settled(n, ctx, e)
        };
        on(&[T::EntityItemDrop]), event::EntitySpawn, nested(), priority(Priority::MONITOR), ignore_cancelled() => |e, n, ctx| {
            item_spawns(n, ctx, e);
            Ok(())
        };
    }
    Ok(())
}

/// Blocks.
fn blocks<P: ConcurrentPlugin>(
    load: &mut Load<P, Concurrent>,
    engine: &Arc<Engine>,
    out: &mut Vec<Handler>,
) -> Result<()> {
    use TriggerKind as T;
    handlers! { engine, load, out;
        on(&[T::MineBlock, T::MineBlockCascade]), event::BlockBreak, priority(Priority::HIGH), ignore_cancelled() => |e, n, ctx| {
            block_break(n, ctx, e);
            Ok(())
        };
        Needs { placed: true, ..Needs::default() }, event::BlockBreak, priority(Priority::MONITOR), ignore_cancelled() => |e, n, ctx| {
            n.placed.broken(ctx, e.world(), e.pos())
        };
        Needs { placed: true, ..Needs::default() }, event::BlockPiston, priority(Priority::MONITOR), ignore_cancelled() => |e, n, ctx| {
            // A piston that retracts pulls against the way it faces.
            let step = face_step(e.facing(), e.extending());
            n.placed.pushed(ctx, e.world(), e.moved(), step)?;
            // Soulshale beta.37 names no blocks when a sticky piston retracts.
            let sticky = Key::of("minecraft:sticky_piston")?;
            if !e.extending() && e.moved().is_empty() && BlockState(e.state()).kind()? == sticky {
                n.placed.pulled(ctx, e.world(), e.pos(), face_step(e.facing(), true))?;
            }
            e.broken().iter().try_for_each(|&pos| n.placed.broken(ctx, e.world(), pos))
        };
        Needs { placed: true, ..on(&[T::PlaceBlock]) }, event::BlockPlace, priority(Priority::MONITOR), ignore_cancelled() => |e, n, ctx| {
            let state = BlockState(e.state());
            n.placed.placed(ctx, e.world(), e.pos(), state.kind()?)?;
            if let Some(set) = n.wants(e.player(), T::PlaceBlock.bit()) {
                let data = TriggerData::new(T::PlaceBlock, e.world(), e.player()).block(e.pos(), state);
                n.run(&set, &mut Trigger::new(n, ctx, data).item(e.item().handle()));
            }
            Ok(())
        };
        on(&[T::BlockItemDrop, T::MineBlock, T::ClickBlock]), event::BlockDrop, nested(), priority(Priority::HIGH), ignore_cancelled() => |e, n, ctx| {
            block_drop(n, ctx, e);
            Ok(())
        };
        ALWAYS, event::BlockDrop, nested(), priority(Priority::MONITOR) => |e, n, ctx| {
            block_settled(n, ctx, e)
        };
    }
    Ok(())
}

/// Projectiles, clicks and fishing.
fn uses<P: ConcurrentPlugin>(
    load: &mut Load<P, Concurrent>,
    engine: &Arc<Engine>,
    out: &mut Vec<Handler>,
) -> Result<()> {
    use TriggerKind as T;
    handlers! { engine, load, out;
        on(&[T::TridentAttack, T::Headshot, T::ProjectileHit]), event::ProjectileLaunch, ignore_cancelled() => |e, n, _ctx| {
            const LATER: TriggerMask = T::TridentAttack.bit() | T::Headshot.bit() | T::ProjectileHit.bit();
            if Key::from_raw(e.kind()) == n.keys.trident
                && let Some(set) = n.wants(e.shooter(), LATER)
                && let Some(player) = n.player(e.shooter())
            {
                player.throws(e.projectile(), set);
            }
            Ok(())
        };
        on(&[T::ProjectileHit]), event::ProjectileHit, ignore_cancelled() => |e, n, ctx| {
            let Some(set) = n.wants_of(e.shooter(), e.projectile(), T::ProjectileHit.bit()) else {
                return Ok(());
            };
            let at = ctx.entity(e.projectile()).location()?;
            let mut data = TriggerData::new(T::ProjectileHit, at.world, e.shooter()).at(at.pos);
            data.projectile = Some(e.projectile());
            match some(e.entity()) {
                Some(hit) => data = data.victim(Some(hit), ctx.entity(hit).kind().ok()),
                None => data = data.block(e.pos(), BlockState(e.state())),
            }
            let mut t = Trigger::new(n, ctx, data);
            n.run(&set, &mut t);
            if t.out.cancelled {
                e.cancel();
            }
            Ok(())
        };
        both(&[T::ShootBow], &[Passive::RapidBows]), event::EntityShootBow, ignore_cancelled() => |e, n, ctx| {
            shoot_bow(n, ctx, e)
        };
        on(&[T::AltClick, T::ClickBlock]), event::PlayerInteract, priority(Priority::HIGH) => |e, n, ctx| {
            clicked(n, ctx, e);
            Ok(())
        };
        passives(&[Passive::FeatherStep]), event::PlayerInteract, ignore_cancelled() => |e, n, ctx| {
            if e.action() == interact::PHYSICAL
                && BlockState(e.state()).kind()? == n.keys.farmland
                && n.total(ctx, e.player(), Passive::FeatherStep, 0) > 0.0
            {
                e.cancel();
            }
            Ok(())
        };
        on(&[T::ClickEntity]), event::PlayerInteractEntity, ignore_cancelled() => |e, n, ctx| {
            if e.hand() == 0 && with_victim(n, ctx, e.player(), T::ClickEntity, 1.0, e.entity()) {
                e.cancel();
            }
            Ok(())
        };
        both(&[T::CatchFish, T::CatchEntity], &[Passive::ReelSpeed]), event::PlayerFish, priority(Priority::HIGH), ignore_cancelled() => |e, n, ctx| {
            fish(n, ctx, e)
        };
    }
    Ok(())
}

/// Items in use and movement.
fn items<P: ConcurrentPlugin>(
    load: &mut Load<P, Concurrent>,
    engine: &Arc<Engine>,
    out: &mut Vec<Handler>,
) -> Result<()> {
    use TriggerKind as T;
    handlers! { engine, load, out;
        both(&[T::DamageItem], &[Passive::Durability]), event::ItemDamage, ignore_cancelled() => |e, n, ctx| {
            item_damage(n, ctx, e)
        };
        on(&[T::BreakItem]), event::ItemBreak => |e, n, ctx| {
            simple(n, ctx, e.entity(), T::BreakItem, 1.0, Some(e.item()));
            Ok(())
        };
        on(&[T::Consume]), event::PlayerItemConsume, priority(Priority::HIGH), ignore_cancelled() => |e, n, ctx| {
            if simple(n, ctx, e.player(), T::Consume, 1.0, Some(e.item())) {
                e.cancel();
            }
            Ok(())
        };
        both(&[T::PotionEffect], &[Passive::PotionDuration]), event::EntityPotionEffect, ignore_cancelled() => |e, n, ctx| {
            potion_effect(n, ctx, e)
        };
        on(&[T::Move]), event::PlayersMoved => |e, n, ctx| {
            moved(n, ctx, e);
            Ok(())
        };
    }
    Ok(())
}
