//! Filters: tests of what triggered an effect (`filters:`).
//!
//! The prefix `not_` turns any of them around. A filter about something the trigger does not
//! have (a block filter on a kill) does not pass.

use soulshale_plugin::prelude::*;

use crate::core::expr::Num;
use crate::core::lookup::{ItemTest, effect_id, lent, tag_keys};
use crate::core::util::{FastSet, namespaced};
use crate::core::yaml::Node;
use crate::engine::compile::Compiler;
use crate::engine::holder::Check;
use crate::engine::placed::Tracked;
use crate::engine::trigger::Trigger;

mod keys;

pub use keys::Keys;
pub use keys::tracked_blocks;

/// The spawn reason of a monster spawner.
const SPAWNER: i64 = soulshale_plugin::abi::events::spawn_reason::SPAWNER as i64;

struct When<F>(u8, F);

impl<F: Fn(&Trigger<'_>) -> bool + Send + Sync> Check for When<F> {
    fn holds(&self, t: &Trigger<'_>) -> bool {
        (self.1)(t)
    }
    fn cost(&self) -> u8 {
        self.0
    }
}

fn when<F: Fn(&Trigger<'_>) -> bool + Send + Sync + 'static>(cost: u8, f: F) -> Option<Box<dyn Check>> {
    Some(Box::new(When(cost, f)))
}

/// The damage types behind the damage causes of Bukkit, which the configuration format uses.
fn damage_types(cause: &str) -> Vec<String> {
    let names: &[&str] = match cause.trim().to_ascii_lowercase().as_str() {
        "fall" => &["fall", "ender_pearl", "stalagmite"],
        "fire" => &["in_fire", "campfire"],
        "fire_tick" => &["on_fire"],
        "hot_floor" => &["hot_floor"],
        "lava" => &["lava"],
        "poison" | "magic" => &["magic", "indirect_magic"],
        "wither" => &["wither"],
        "drowning" => &["drown"],
        "suffocation" => &["in_wall"],
        "cramming" => &["cramming"],
        "void" => &["out_of_world"],
        "world_border" => &["outside_border"],
        "starvation" => &["starve"],
        "contact" => &["cactus", "sweet_berry_bush"],
        "thorns" => &["thorns"],
        "freeze" => &["freeze"],
        "lightning" => &["lightning_bolt"],
        "dragon_breath" => &["dragon_breath"],
        "sonic_boom" => &["sonic_boom"],
        "fly_into_wall" => &["fly_into_wall"],
        "dryout" => &["dry_out"],
        "kill" | "suicide" => &["generic_kill"],
        "falling_block" => &["falling_block", "falling_anvil", "falling_stalactite"],
        "entity_attack" | "entity_sweep_attack" => {
            &["mob_attack", "mob_attack_no_aggro", "player_attack", "sting", "spear", "mace_smash"]
        }
        "projectile" => &[
            "arrow",
            "trident",
            "mob_projectile",
            "fireball",
            "unattributed_fireball",
            "thrown",
            "spit",
            "wither_skull",
            "wind_charge",
        ],
        "block_explosion" => &["explosion", "bad_respawn_point"],
        "entity_explosion" => &["player_explosion", "fireworks", "explosion"],
        // A damage type of the game or a data pack.
        other => return vec![namespaced(other)],
    };
    names.iter().map(|n| format!("minecraft:{n}")).collect()
}

/// Whether a value of a crop's `age` is the last one.
fn fully_grown(t: &Trigger<'_>) -> bool {
    let Some(block) = t.data.block else {
        return false;
    };
    let Ok(kind) = block.state.kind() else {
        return false;
    };
    match t.engine.keys.max_age(kind) {
        // Blocks that do not grow in stages (melons, kelp) are always ripe.
        None => true,
        Some(max) => block
            .state
            .property("age")
            .ok()
            .flatten()
            .and_then(|a| a.parse::<u8>().ok())
            .is_some_and(|a| a >= max),
    }
}

/// How much durability an item has left, `None` for one without.
fn durability(t: &Trigger<'_>) -> Option<i64> {
    let item = lent(t.item?);
    let number = |name: &str| item.component(name).ok()?.trim_end_matches(['b', 's']).parse::<i64>().ok();
    let max = number("minecraft:max_damage")?;
    Some(max - number("minecraft:damage").unwrap_or(0))
}

/// Entity groups that are no entity type.
#[derive(Default)]
struct Entities {
    types: FastSet<Key>,
    monsters: bool,
    animals: bool,
}

/// Makes a filter; `None` when there is none with that name or its value is wrong.
#[allow(clippy::cast_precision_loss, reason = "durability is small")]
pub fn build(id: &str, value: &Node, at: &str, c: &mut Compiler<'_>) -> Option<Box<dyn Check>> {
    match id {
        "entities" => {
            let mut entities = Entities::default();
            for name in value.strings() {
                match name.trim().to_ascii_lowercase().as_str() {
                    "monster" | "monsters" => entities.monsters = true,
                    "animal" | "animals" => entities.animals = true,
                    other => {
                        entities.types.extend(c.keys(at, "minecraft:entity_type", &Node::Str(other.into())))
                    }
                }
            }
            when(0, move |t| {
                t.data.victim_kind.is_some_and(|k| {
                    entities.types.contains(&k)
                        || (entities.monsters && t.engine.keys.is_monster(k))
                        || (entities.animals && t.engine.keys.is_animal(k))
                })
            })
        }
        "blocks" => {
            let blocks = c.keys(at, "minecraft:block", value);
            when(1, move |t| t.data.block.is_some_and(|b| b.state.kind().is_ok_and(|k| blocks.contains(&k))))
        }
        "items" => {
            let items: ItemTest = c.items(at, value);
            when(2, move |t| match t.item {
                Some(item) => items.matches(item),
                None => t.out.drops.iter().any(|d| items.matches(d.handle())),
            })
        }
        "damage_cause" | "damage_type" => {
            let mut types = FastSet::default();
            for cause in value.strings() {
                for name in damage_types(&cause) {
                    types.extend(Key::of(&name).ok());
                }
            }
            when(0, move |t| t.data.damage_type.is_some_and(|d| types.contains(&d)))
        }
        "potion_effect" | "potion_effects" => {
            let mut effects = FastSet::default();
            for name in value.strings() {
                effects.extend(Key::of(&effect_id(&name)).ok());
            }
            when(0, move |t| t.data.effect.is_some_and(|e| effects.contains(&e)))
        }
        other => about_state(other, value, at, c),
    }
}

/// Filters about the state of what is involved.
#[allow(clippy::cast_precision_loss, reason = "durability is small")]
fn about_state(id: &str, value: &Node, at: &str, c: &mut Compiler<'_>) -> Option<Box<dyn Check>> {
    let wanted = value.as_bool();
    match id {
        "is_boss" => {
            let wanted = wanted?;
            when(0, move |t| {
                let boss = t.data.victim_kind.is_some_and(|k| t.engine.keys.is_boss(k));
                boss == wanted
            })
        }
        "on_max_health" => {
            let wanted = wanted?;
            when(2, move |t| {
                let Some(victim) = t.data.victim.map(|v| t.ctx.entity(v)) else {
                    return false;
                };
                let full = victim.health().and_then(|h| Ok(h >= victim.max_health()?)).unwrap_or(false);
                full == wanted
            })
        }
        "from_spawner" => {
            let wanted = wanted?;
            when(1, move |t| {
                t.data
                    .victim
                    .is_some_and(|v| (t.ctx.entity(v).spawn_reason().unwrap_or(0) == SPAWNER) == wanted)
            })
        }
        "player_placed" => {
            let wanted = wanted?;
            when(4, move |t| {
                t.data.block.is_some_and(|b| t.engine.placed.is_placed(t.ctx, t.data.world, b.pos) == wanted)
            })
        }
        "fully_grown" => {
            let wanted = wanted?;
            when(3, move |t| fully_grown(t) == wanted)
        }
        "item_durability_below" => {
            let limit = c.num(at, value, 0.0);
            when(3, move |t| durability(t).is_some_and(|d| (d as f64) < limit.eval(t)))
        }
        "item_durability_over" => {
            let limit = c.num(at, value, 0.0);
            when(3, move |t| durability(t).is_some_and(|d| (d as f64) > limit.eval(t)))
        }
        "skill" | "skills" => {
            let names: Vec<u32> = value.strings().iter().map(|n| c.engine.intern(n)).collect();
            when(0, move |t| names.contains(&t.data.param))
        }
        "above_value" => value_limit(c.num(at, value, 0.0), true),
        "below_value" => value_limit(c.num(at, value, 0.0), false),
        "victim_has_effect" => {
            let mut names: Vec<String> = Vec::new();
            for name in value.strings() {
                names.push(effect_id(&name));
            }
            when(5, move |t| {
                t.data
                    .victim
                    .and_then(|v| t.ctx.entity(v).nbt().ok())
                    .is_some_and(|nbt| names.iter().any(|n| nbt.contains(n.as_str())))
            })
        }
        _ => None,
    }
}

fn value_limit(limit: Num, above: bool) -> Option<Box<dyn Check>> {
    when(0, move |t| {
        let limit = limit.eval(t);
        if above { t.data.value > limit } else { t.data.value < limit }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_filter_without_blocks_tracks_every_block() {
        let tracked = |yaml| tracked_blocks(&Node::parse(yaml).unwrap()).all;
        assert!(tracked("- id: multiply_drops\n  filters:\n    player_placed: false\n"));
        assert!(!tracked("- id: multiply_drops\n  filters:\n    fully_grown: true\n"));
    }

    #[test]
    fn causes_become_damage_types() {
        assert_eq!(damage_types("FIRE_TICK"), ["minecraft:on_fire"]);
        assert_eq!(damage_types("magic"), damage_types("poison"));
        assert_eq!(damage_types("mypack:acid"), ["mypack:acid"]);
        assert!(damage_types("fall").contains(&"minecraft:fall".to_owned()));
    }
}
