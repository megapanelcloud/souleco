//! Effects on damage and on the entity that was hit.

use std::sync::Arc;

use soulshale_plugin::abi::worlds::lightning_flag;
use soulshale_plugin::abi::{Aabb, WorldHandle};
use soulshale_plugin::prelude::*;
use soulshale_plugin::{Damage, raw};

use crate::core::util;
use crate::engine::Engine;
use crate::engine::effects::{after_event, count, number, run, ticks};
use crate::engine::trigger::Trigger;

/// Damage above this is a mistake in a configuration.
const MAX_DAMAGE: f64 = 100_000.0;

#[allow(clippy::cast_possible_truncation, reason = "clamped")]
fn amount(value: f64) -> f32 {
    value.clamp(0.0, MAX_DAMAGE) as f32
}

/// Damage from the player, whatever protection from the last hit is left.
fn hit(ctx: &Ctx<'_>, player: Uuid, victim: Uuid, damage: f64, kind: &str) -> Result<bool> {
    let entity = ctx.entity(victim);
    entity.set_no_damage_ticks(0)?;
    entity.damage(amount(damage), &Damage::of(Key::of(kind)?).by(player))
}

/// What a bolt of the game reaches: 3 blocks to each side, from 3 below to 9 above.
fn bolt_reach(at: Vec3) -> Aabb {
    Aabb {
        min: Vec3 { x: at.x - 3.0, y: at.y - 3.0, z: at.z - 3.0 },
        max: Vec3 { x: at.x + 3.0, y: at.y + 9.0, z: at.z + 3.0 },
    }
}

/// A bolt that names the player as the cause of its damage, so that protection plugins can tell.
/// The game's own bolt names nobody, whatever its cause is set to: it only shows here and the
/// player deals the damage. No fire is lit. The first bolt hurts even right after a hit.
fn bolt(ctx: &Ctx<'_>, world: WorldHandle, at: Vec3, player: Uuid, first: bool) -> Result<()> {
    raw::worlds::strike_lightning(ctx, world, at, lightning_flag::VISUAL_ONLY)?;
    let source = Damage::of(Key::of("minecraft:lightning_bolt")?).by(player);
    for found in ctx.world(world).entities_in(bolt_reach(at), Key::NONE)? {
        let entity = ctx.entity(found.uuid);
        // Only what lives has health; items and arrows are left alone.
        if util::is(found.uuid, player) || !entity.health().is_ok_and(|h| h > 0.0) {
            continue;
        }
        if first {
            let _ = entity.set_no_damage_ticks(0);
        }
        let _ = entity.damage(5.0, &source);
    }
    Ok(())
}

/// Whether the hit is a critical one as the game counts it: falling and not sprinting.
fn is_critical(t: &Trigger<'_>) -> Result<bool> {
    let p = t.player();
    Ok(p.fall_distance()? > 0.0 && !p.on_ground()? && !p.sprinting()? && !p.gliding()?)
}

/// One step of bleeding; schedules the next.
fn bleed(ctx: &Ctx<'_>, player: Uuid, victim: Uuid, damage: f64, left: u32, pause: u64) -> Result<()> {
    if ctx.entity(victim).health()? <= 0.0 {
        return Ok(());
    }
    hit(ctx, player, victim, damage, "minecraft:magic")?;
    if left > 1 {
        scheduler::run_on(Owner::of_entity(victim), pause, move |ctx| {
            bleed(ctx, player, victim, damage, left - 1, pause)
        })?;
    }
    Ok(())
}

/// Registers this group.
pub fn register(engine: &Engine) {
    hits(engine);
    around(engine);
    strikes(engine);
    forces(engine);
}

/// Effects on a hit and on the one hit.
fn hits(engine: &Engine) {
    number(engine, "damage_multiplier", "multiplier", |t, v| {
        t.out.amount *= v.max(0.0);
        Ok(true)
    });
    number(engine, "add_damage", "damage", |t, v| {
        t.out.amount = (t.out.amount + v).max(0.0);
        Ok(true)
    });
    number(engine, "crit_multiplier", "multiplier", |t, v| {
        if !is_critical(t)? {
            return Ok(false);
        }
        t.out.amount *= v.max(0.0);
        Ok(true)
    });
    engine.register_effect("damage_victim", |args| {
        let damage = args.need_num("damage")?;
        // Damage from the player counts as their attack; without it, as their magic.
        let as_player = args.bool("use_source", true);
        run(move |t| {
            let Some(victim) = t.data.victim else {
                return Ok(false);
            };
            let (player, damage) = (t.data.player, damage.eval(t));
            let kind = if as_player { "minecraft:player_attack" } else { "minecraft:magic" };
            after_event(t, victim, 0, move |_, ctx| hit(ctx, player, victim, damage, kind).map(|_| ()))
        })
    });
    engine.register_effect("damage_twice", |_| {
        run(|t| {
            let Some(victim) = t.data.victim else {
                return Ok(false);
            };
            // The second hit deals what the first does after all effects that ran before.
            let (player, damage) = (t.data.player, t.out.amount);
            after_event(t, victim, 5, move |_, ctx| {
                hit(ctx, player, victim, damage, "minecraft:player_attack")?;
                Ok(())
            })
        })
    });
    engine.register_effect("bleed", |args| {
        let (damage, amount) = (args.need_num("damage")?, args.need_num("amount")?);
        let interval = args.num("interval", 20.0);
        run(move |t| {
            let Some(victim) = t.data.victim else {
                return Ok(false);
            };
            let (player, damage) = (t.data.player, damage.eval(t));
            let (left, pause) = (count(amount.eval(t), 200), u64::from(count(interval.eval(t), 1200)).max(1));
            if left == 0 {
                return Ok(false);
            }
            after_event(t, victim, pause, move |_, ctx| bleed(ctx, player, victim, damage, left, pause))
        })
    });
}

/// Effects on what is around, armour and short states.
fn around(engine: &Engine) {
    engine.register_effect("damage_nearby_entities", |args| {
        let (damage, radius) = (args.need_num("damage")?, args.need_num("radius")?);
        let as_player = args.bool("damage_as_player", true);
        let damage_self = args.bool("damage_self", false);
        run(move |t| {
            let at = t.location()?;
            let (player, victim) = (t.data.player, t.data.victim);
            let (damage, radius) = (damage.eval(t), radius.eval(t).clamp(0.0, 32.0));
            let world = t.data.world;
            after_event(t, player, 0, move |_, ctx| {
                let kind = if as_player { "minecraft:player_attack" } else { "minecraft:magic" };
                for uuid in ctx.world(world).entities_near(at, radius, Key::NONE)? {
                    let is_self = util::is(uuid, player);
                    if victim.is_some_and(|v| util::is(v, uuid)) || (is_self && !damage_self) {
                        continue;
                    }
                    // Only what lives has health; items and arrows are left alone.
                    if !ctx.entity(uuid).health().is_ok_and(|h| h > 0.0) {
                        continue;
                    }
                    let source = Damage::of(Key::of(kind)?);
                    // Named as the cause, so that protection plugins can tell who did it.
                    let source = if is_self { source } else { source.by(player) };
                    let _ = ctx.entity(uuid).damage(amount(damage), &source);
                }
                Ok(())
            })
        })
    });
    engine.register_effect("damage_armor", |args| {
        let damage = args.need_num("damage")?;
        run(move |t| {
            let Some(victim) = t.data.victim else {
                return Ok(false);
            };
            let wear = ticks(damage.eval(t));
            after_event(t, victim, 0, move |_, ctx| {
                let entity = ctx.entity(victim);
                for slot in ["armor.head", "armor.chest", "armor.legs", "armor.feet"] {
                    let Ok(stack) = entity.slot(slot) else {
                        continue;
                    };
                    if !stack.is_empty() {
                        let worn = raw::items::damage_item(stack.handle(), wear, false)?;
                        entity.set_slot(slot, &ItemStack::from_handle(worn))?;
                    }
                }
                Ok(())
            })
        })
    });
    engine.register_effect("clear_invulnerability", |_| {
        run(|t| {
            let Some(victim) = t.data.victim else {
                return Ok(false);
            };
            after_event(t, victim, 1, move |_, ctx| ctx.entity(victim).set_no_damage_ticks(0))
        })
    });
    number(engine, "set_freeze_ticks", "ticks", |t, v| {
        let Some(victim) = t.data.victim else {
            return Ok(false);
        };
        t.ctx.entity(victim).set_freeze_ticks(i64::from(ticks(v)))?;
        Ok(true)
    });
    number(engine, "burn_victim", "ticks", |t, v| {
        let Some(victim) = t.data.victim else {
            return Ok(false);
        };
        t.ctx.entity(victim).set_fire_ticks(i64::from(ticks(v)))?;
        Ok(true)
    });
}

/// Rooting, lightning and explosions.
fn strikes(engine: &Engine) {
    // Rooted and harmless: status effects end by themselves, also when the entity is unloaded
    // meanwhile, which a switched-off AI would not.
    number(engine, "strip_ai", "duration", |t, v| {
        let Some(victim) = t.data.victim else {
            return Ok(false);
        };
        let entity = t.ctx.entity(victim);
        for name in ["minecraft:slowness", "minecraft:weakness"] {
            entity.add_effect(Key::of(name)?, ticks(v), 127, 0)?;
        }
        Ok(true)
    });
    engine.register_effect("strike_lightning", |args| {
        let amount = args.num("amount", 1.0);
        run(move |t| {
            let (at, world, player) = (t.location()?, t.data.world, t.data.player);
            for i in 0..count(amount.eval(t), 20) {
                after_event(t, player, u64::from(i) * 2, move |_, ctx| bolt(ctx, world, at, player, i == 0))?;
            }
            Ok(true)
        })
    });
    engine.register_effect("smite", |args| {
        let damage = args.need_num("damage")?;
        let silent = args.bool("silent", false);
        run(move |t| {
            let Some(victim) = t.data.victim else {
                return Ok(false);
            };
            let (at, world, player) = (t.location()?, t.data.world, t.data.player);
            let damage = damage.eval(t);
            after_event(t, victim, 0, move |_, ctx| {
                if !silent {
                    raw::worlds::strike_lightning(ctx, world, at, lightning_flag::VISUAL_ONLY)?;
                }
                hit(ctx, player, victim, damage, "minecraft:lightning_bolt")?;
                Ok(())
            })
        })
    });
    engine.register_effect("create_explosion", |args| {
        let power = args.need_num("power")?;
        let amount = args.num("amount", 1.0);
        let fire = args.bool("start_fires", false);
        let breaks = args.bool("destroy_blocks", true);
        run(move |t| {
            let (at, world, player) = (t.location()?, t.data.world, t.data.player);
            #[allow(clippy::cast_possible_truncation, reason = "clamped")]
            let power = power.eval(t).clamp(0.0, 20.0) as f32;
            let flags = crate::engine::effects::world::explosion_flags(fire, breaks);
            for i in 0..count(amount.eval(t), 20) {
                after_event(t, player, u64::from(i) * 2, move |_, ctx| {
                    ctx.world(world).explode(at, power, flags, player)
                })?;
            }
            Ok(true)
        })
    });
}

/// Pulling and extra arrows.
fn forces(engine: &Engine) {
    // Pulls the victim (or the player, without one) to where it happened, or the victim to the
    // player.
    engine.register_effect("pull_to_location", |args| {
        let velocity = args.need_num("velocity")?;
        run(move |t| {
            let speed = velocity.eval(t).clamp(-10.0, 10.0);
            let target = match (t.data.location, t.data.victim) {
                (Some(at), _) => (t.data.player, at),
                (None, Some(victim)) => (victim, t.player().location()?.pos),
                (None, None) => (t.data.player, t.location()?),
            };
            pull(t, target.0, target.1, speed)
        })
    });
    // More arrows for one shot, for `shoot_bow`.
    engine.register_effect("extra_arrows", |args| {
        let (amount, spread) = (args.need_num("amount")?, args.num("scatter", 10.0));
        run(move |t| {
            let Some(arrow) = t.data.projectile else {
                return Ok(false);
            };
            let (amount, spread) = (count(amount.eval(t), 20), spread.eval(t));
            // The arrow is in the world once the event is over.
            after_event(t, t.data.player, 0, move |_, ctx| more_arrows(ctx, arrow, amount, spread))
        })
    });
    engine.register_effect("drag_to_player", |args| {
        let velocity = args.need_num("velocity")?;
        run(move |t| {
            let Some(victim) = t.data.victim else {
                return Ok(false);
            };
            let speed = velocity.eval(t).clamp(-10.0, 10.0);
            let at = t.player().location()?.pos;
            pull(t, victim, at, speed)
        })
    });
}

/// Sends copies of an arrow to both sides of it, `scatter` degrees apart.
fn more_arrows(ctx: &Ctx<'_>, arrow: Uuid, amount: u32, spread: f64) -> Result<()> {
    let original = ctx.entity(arrow);
    let (at, velocity) = (original.location()?, raw::entities::velocity(ctx, arrow)?);
    let (kind, data) = (original.kind()?, original.nbt()?);
    for i in 0..amount {
        let side = if i % 2 == 0 { 1.0 } else { -1.0 };
        let (sin, cos) = (side * spread * f64::from(i / 2 + 1)).to_radians().sin_cos();
        let turned = Vec3 {
            x: velocity.x * cos - velocity.z * sin,
            y: velocity.y,
            z: velocity.x * sin + velocity.z * cos,
        };
        let copy = ctx.entity(ctx.world(at.world).spawn(kind, at.pos, at.yaw, at.pitch, "{}")?);
        copy.merge_nbt(&data)?;
        // Only the first one was paid for.
        copy.merge_nbt("{pickup:2b}")?;
        copy.set_velocity(turned)?;
    }
    Ok(())
}

fn pull(t: &Trigger<'_>, entity: Uuid, to: Vec3, speed: f64) -> Result<bool> {
    let from = t.ctx.entity(entity).location()?.pos;
    let distance = util::distance(from, to);
    if distance < 0.5 {
        return Ok(false);
    }
    let scale = speed / distance;
    let velocity = Vec3 {
        x: (to.x - from.x) * scale,
        y: (to.y - from.y) * scale + 0.2 * speed.signum(),
        z: (to.z - from.z) * scale,
    };
    after_event(t, entity, 0, move |_: &Arc<Engine>, ctx| ctx.entity(entity).set_velocity(velocity))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bolt_reaches_what_the_bolt_of_the_game_does() {
        let reach = bolt_reach(Vec3 { x: 10.0, y: 64.0, z: -10.0 });
        assert_eq!((reach.min.x, reach.min.y, reach.min.z), (7.0, 61.0, -13.0));
        assert_eq!((reach.max.x, reach.max.y, reach.max.z), (13.0, 73.0, -7.0));
    }
}
