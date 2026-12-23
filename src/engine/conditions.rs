//! Conditions: tests of the player and the world at the moment an effect wants to run.
//!
//! Every condition can be turned around with `inverse: true` or the prefix `not_`.

use std::sync::OnceLock;

use soulshale_plugin::abi::worlds::weather;
use soulshale_plugin::prelude::*;
use soulshale_plugin::services;

use crate::core::expr::Num;
use crate::core::inv;
use crate::core::lookup::custom_id;
use crate::core::util::{FastSet, block_at, namespaced};
use crate::engine::compile::Args;
use crate::engine::holder::Check;
use crate::engine::trigger::{Slot, SlotSet, Trigger};

/// A condition made of a closure and its cost.
struct When<F>(u8, F);

impl<F: Fn(&Trigger<'_>) -> bool + Send + Sync> Check for When<F> {
    fn holds(&self, t: &Trigger<'_>) -> bool {
        (self.1)(t)
    }
    fn cost(&self) -> u8 {
        self.0
    }
}

/// A condition of a closure; see [`Check::cost`].
pub fn when<F: Fn(&Trigger<'_>) -> bool + Send + Sync + 'static>(cost: u8, f: F) -> Option<Box<dyn Check>> {
    Some(Box::new(When(cost, f)))
}

/// A condition on a flag of the player; `args.<own name>: false` turns it around.
fn flag(
    args: &mut Args<'_, '_>,
    name: &'static str,
    get: fn(&Trigger<'_>) -> Result<bool>,
) -> Option<Box<dyn Check>> {
    let wanted = args.bool(name, true);
    when(1, move |t| get(t).unwrap_or(false) == wanted)
}

/// A comparison of a number of the player with an argument.
fn compare(limit: Num, above: bool, get: fn(&Trigger<'_>) -> Result<f64>) -> Option<Box<dyn Check>> {
    when(1, move |t| {
        get(t).is_ok_and(|v| {
            let limit = limit.eval(t);
            if above { v >= limit } else { v < limit }
        })
    })
}

fn health_percent(t: &Trigger<'_>) -> Result<f64> {
    let max = t.player().max_health()?;
    Ok(if max > 0.0 { t.player().health()? / max * 100.0 } else { 0.0 })
}

/// The dimension ids a configured world name can mean: `world_nether` of Bukkit, `the_nether`,
/// `minecraft:the_nether`.
pub fn world_ids(name: &str) -> [String; 2] {
    let name = name.trim().to_ascii_lowercase();
    let vanilla = match name.as_str() {
        "world" => "minecraft:overworld".to_owned(),
        "world_nether" | "world_the_nether" | "nether" => "minecraft:the_nether".to_owned(),
        "world_the_end" | "end" => "minecraft:the_end".to_owned(),
        other => namespaced(other),
    };
    [vanilla, name]
}

/// Worlds a configuration names. A world is looked up once, when it exists.
#[derive(Default)]
pub struct Worlds(Vec<([String; 2], OnceLock<WorldHandle>)>);

impl Worlds {
    /// The worlds with these names.
    #[must_use]
    pub fn new(names: &[String]) -> Worlds {
        Worlds(names.iter().map(|n| (world_ids(n), OnceLock::new())).collect())
    }

    /// Whether a world is one of them.
    #[must_use]
    pub fn contains(&self, world: WorldHandle) -> bool {
        self.0.iter().any(|(names, found)| {
            let known = found.get().copied().or_else(|| {
                let world = names.iter().find_map(|n| World::find(n).ok())?.0;
                Some(*found.get_or_init(|| world))
            });
            known.is_some_and(|w| World(w) == World(world))
        })
    }
}

impl Check for Worlds {
    fn holds(&self, t: &Trigger<'_>) -> bool {
        self.contains(t.data.world)
    }
    fn cost(&self) -> u8 {
        0
    }
}

/// Makes a condition; `None` when there is none with that name or an argument is wrong.
#[allow(clippy::cast_precision_loss, reason = "levels and food are small")]
pub fn build(id: &str, args: &mut Args<'_, '_>) -> Option<Box<dyn Check>> {
    match id {
        "is_sneaking" => flag(args, "is_sneaking", |t| t.player().sneaking()),
        "is_sprinting" => flag(args, "is_sprinting", |t| t.player().sprinting()),
        "is_on_elytra" => flag(args, "is_on_elytra", |t| t.player().gliding()),
        "is_in_swim_pose" => flag(args, "is_in_swim_pose", |t| t.player().swimming()),
        "is_in_flight" => flag(args, "is_in_flight", |t| t.player().flying()),
        "is_burning" => flag(args, "is_burning", |t| Ok(t.player().fire_ticks()? > 0)),
        "is_dropping" => {
            flag(args, "is_dropping", |t| Ok(t.player().fall_distance()? > 0.0 && !t.player().on_ground()?))
        }
        "in_air" => flag(args, "in_air", |t| {
            if t.player().on_ground()? {
                return Ok(false);
            }
            let feet = block_at(t.player().location()?.pos);
            let world = t.ctx.world(t.data.world);
            let below = BlockPos { y: feet.y - 1, ..feet };
            let air = |s: soulshale_plugin::BlockState| Ok::<_, Error>(t.engine.keys.is_air(s.kind()?));
            Ok(air(world.block(feet)?)? && air(world.block(below)?)?)
        }),
        "in_water" => flag(args, "in_water", |t| {
            let feet = block_at(t.player().location()?.pos);
            Ok(t.ctx.world(t.data.world).block(feet)?.kind()? == t.engine.keys.water)
        }),
        "inside_block" => {
            let blocks = args.keys("blocks", "minecraft:block");
            when(2, move |t| {
                t.player()
                    .location()
                    .and_then(|l| t.ctx.world(t.data.world).block(block_at(l.pos))?.kind())
                    .is_ok_and(|k| blocks.contains(&k))
            })
        }
        "on_block" => {
            let blocks = args.keys("blocks", "minecraft:block");
            when(2, move |t| {
                t.player()
                    .location()
                    .and_then(|l| {
                        let at = block_at(Vec3 { y: l.pos.y - 0.2, ..l.pos });
                        t.ctx.world(t.data.world).block(at)?.kind()
                    })
                    .is_ok_and(|k| blocks.contains(&k))
            })
        }
        "in_world" => {
            let names = args.node(if args.node.has("worlds") { "worlds" } else { "world" }).strings();
            if names.is_empty() {
                args.note("the argument `world` is missing");
                return None;
            }
            Some(Box::new(Worlds::new(&names)))
        }
        "in_biome" => {
            let biomes: FastSet<Key> = args.keys("biomes", "minecraft:worldgen/biome");
            when(2, move |t| {
                t.player()
                    .location()
                    .and_then(|l| t.ctx.world(t.data.world).biome(block_at(l.pos)))
                    .is_ok_and(|b| biomes.contains(&b))
            })
        }
        "is_storm" => flag(args, "is_storm", |t| Ok(World(t.data.world).weather()?.raining != 0)),
        "is_thundering" => {
            flag(args, "is_thundering", |t| Ok(World(t.data.world).weather()?.weather == weather::THUNDER))
        }
        "is_nighttime" => flag(args, "is_nighttime", |t| {
            Ok((13_000..23_000).contains(&World(t.data.world).time()?.rem_euclid(24_000)))
        }),
        "is_day" => flag(args, "is_day", |t| {
            Ok(!(13_000..23_000).contains(&World(t.data.world).time()?.rem_euclid(24_000)))
        }),
        other => by_value(other, args),
    }
}

/// Conditions that compare a number, look into the inventory or ask other plugins.
#[allow(clippy::cast_precision_loss, reason = "levels and food are small")]
fn by_value(id: &str, args: &mut Args<'_, '_>) -> Option<Box<dyn Check>> {
    match id {
        "above_health" => compare(args.need_num("health")?, true, |t| t.player().health()),
        "health_under" => compare(args.need_num("health")?, false, |t| t.player().health()),
        "health_percent_over" => compare(args.need_num("percent")?, true, health_percent),
        "below_health_percent" => compare(args.need_num("percent")?, false, health_percent),
        "food_level_over" => compare(args.need_num("hunger")?, true, |t| Ok(t.player().food()? as f64)),
        "food_level_under" => compare(args.need_num("hunger")?, false, |t| Ok(t.player().food()? as f64)),
        "xp_level_over" => compare(args.need_num("level")?, true, |t| Ok(t.player().xp_level()? as f64)),
        "xp_level_under" => compare(args.need_num("level")?, false, |t| Ok(t.player().xp_level()? as f64)),
        "height_over" => compare(args.need_num("y")?, true, |t| Ok(t.player().location()?.pos.y)),
        "height_under" => compare(args.need_num("y")?, false, |t| Ok(t.player().location()?.pos.y)),
        "holds_permission" => {
            let node = args.need_text("permission")?;
            when(1, move |t| Player::new(t.data.player).has_permission(&node).unwrap_or(false))
        }
        "carries_item" => {
            let node = args.node("item");
            let items = args.compiler.items(args.at, node);
            when(9, move |t| {
                inv::all(t.ctx, t.data.player, inv::SLOTS)
                    .is_ok_and(|stacks| stacks.iter().any(|s| items.matches(s.handle())))
            })
        }
        // A talisman that works for the player now (after limits and levels).
        "has_talisman" => {
            let id = format!("talismans:{}", args.need_text("talisman")?.trim().to_ascii_lowercase());
            when(1, move |t| {
                let state = t.engine.player(t.data.player);
                state.is_some_and(|s| s.active().holders.iter().any(|a| *a.holder.id == *id))
            })
        }
        // In a hand or worn, as effects of custom items usually work.
        "has_ecoitem" => {
            let id = args.need_text("item")?.trim().to_ascii_lowercase();
            let id = if id.contains(':') { id } else { format!("ecoitems:{id}") };
            when(6, move |t| {
                Slot::EQUIPMENT.into_iter().any(|slot| {
                    inv::special_at(t.ctx, t.data.player, slot)
                        .ok()
                        .flatten()
                        .and_then(|s| custom_id(s.handle()))
                        .is_some_and(|found| found == id)
                })
            })
        }
        "provider_in_slot" => {
            let slots = args.node("slots").strings().join(",");
            let slots = SlotSet::parse(&slots).map_err(|e| args.note(e)).ok()?;
            // An item found by its number may be the held one, or worn.
            when(1, move |t| {
                let worn = || match t.slot {
                    Slot::Inventory(n) => {
                        let held = inv::number(t.ctx, t.data.player, Slot::MainHand).ok().flatten();
                        Slot::equipment_at(n, held)
                    }
                    _ => None,
                };
                slots.contains(t.slot) || worn().is_some_and(|s| slots.contains(s))
            })
        }
        "placeholder_is" => {
            let (placeholder, value) = (args.need_text("placeholder")?, args.need_text("value")?);
            when(5, move |t| {
                services::resolve_placeholders(Some(t.data.player), &placeholder)
                    .is_ok_and(|v| v.eq_ignore_ascii_case(&value))
            })
        }
        "expression" | "require" => {
            let value = args.need_num("expression")?;
            when(2, move |t| value.eval(t) != 0.0)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_names() {
        assert_eq!(world_ids("world")[0], "minecraft:overworld");
        assert_eq!(world_ids("World_The_Nether")[0], "minecraft:the_nether");
        assert_eq!(world_ids("world_nether")[0], "minecraft:the_nether");
        assert_eq!(world_ids("the_end")[0], "minecraft:the_end");
        assert_eq!(world_ids("my:mine")[0], "my:mine");
        assert_eq!(world_ids("mining")[1], "mining");
    }
}
