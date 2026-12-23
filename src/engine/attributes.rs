//! Attributes of players that permanent effects change.
//!
//! All effects on one attribute are summed up into at most two modifiers (added and multiplied),
//! so a player never carries more than those, and only a changed total is written.

use soulshale_plugin::prelude::*;

use crate::core::lent;

/// How a value changes an attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Change {
    /// The values are added.
    Add,
    /// The values are multiplied (1 changes nothing).
    Multiply,
}

/// An attribute with the way it changes: an index into [`NAMES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Attribute {
    /// The index of the attribute.
    pub index: u8,
    /// How it changes.
    pub change: Change,
}

/// The attributes effects can change.
pub const NAMES: [&str; 21] = [
    "minecraft:max_health",
    "minecraft:movement_speed",
    "minecraft:attack_speed",
    "minecraft:attack_damage",
    "minecraft:attack_knockback",
    "minecraft:armor",
    "minecraft:armor_toughness",
    "minecraft:knockback_resistance",
    "minecraft:luck",
    "minecraft:block_break_speed",
    "minecraft:mining_efficiency",
    "minecraft:block_interaction_range",
    "minecraft:entity_interaction_range",
    "minecraft:gravity",
    "minecraft:jump_strength",
    "minecraft:safe_fall_distance",
    "minecraft:fall_damage_multiplier",
    "minecraft:step_height",
    "minecraft:sneaking_speed",
    "minecraft:oxygen_bonus",
    "minecraft:water_movement_efficiency",
];

/// The place of `max_health` in [`NAMES`].
const MAX_HEALTH: u8 = 0;

const ADD_ID: &str = "souleco:add";
const MULTIPLY_ID: &str = "souleco:multiply";

impl Attribute {
    /// The attribute with a name (with or without `minecraft:`).
    #[must_use]
    pub fn named(name: &str, change: Change) -> Option<Attribute> {
        let name = crate::core::util::namespaced(name);
        let index = NAMES.iter().position(|n| *n == name)?;
        Some(Attribute { index: u8::try_from(index).ok()?, change })
    }
}

/// The registry keys of [`NAMES`], resolved once.
pub struct Keys(Vec<Option<Key>>);

impl Keys {
    /// Resolves the names.
    #[must_use]
    pub fn resolve() -> Keys {
        Keys(NAMES.iter().map(|n| Key::of(n).ok()).collect())
    }

    fn get(&self, attribute: Attribute) -> Option<Key> {
        self.0.get(usize::from(attribute.index)).copied().flatten()
    }
}

/// The totals wanted for a player, sorted.
pub type Totals = Vec<(Attribute, f64)>;

/// Adds a value to the totals.
pub fn accumulate(totals: &mut Totals, attribute: Attribute, value: f64) {
    match totals.iter_mut().find(|(a, _)| *a == attribute) {
        Some((_, total)) => match attribute.change {
            Change::Add => *total += value,
            Change::Multiply => *total *= value,
        },
        None => totals.push((attribute, value)),
    }
}

/// Whether the totals change how much health a player can have.
#[must_use]
pub fn has_health(totals: &Totals) -> bool {
    totals.iter().any(|(a, _)| a.index == MAX_HEALTH)
}

/// Writes the difference between what is applied and what is wanted. Returns what is applied now.
#[allow(clippy::float_cmp, reason = "an unchanged total is bit for bit the same")]
pub fn apply(ctx: &Ctx<'_>, player: Uuid, keys: &Keys, applied: &Totals, wanted: Totals) -> Totals {
    let entity = ctx.entity(player);
    let neutral = |a: Attribute| if a.change == Change::Add { 0.0 } else { 1.0 };
    let mut wanted: Totals = wanted.into_iter().filter(|(a, v)| *v != neutral(*a)).collect();
    wanted.sort_unstable_by_key(|(a, _)| *a);
    for (attribute, _) in applied.iter().filter(|(a, _)| !wanted.iter().any(|(w, _)| w == a)) {
        if let Some(key) = keys.get(*attribute) {
            let _ = entity.remove_modifier(key, id(attribute.change));
        }
    }
    for (attribute, value) in &wanted {
        let before = applied.iter().find(|(a, _)| a == attribute);
        if before.is_some_and(|(_, v)| v == value) {
            continue;
        }
        let Some(key) = keys.get(*attribute) else {
            continue;
        };
        let (amount, operation) = match attribute.change {
            Change::Add => (*value, 0),
            // `add_multiplied_total` multiplies with 1 + amount.
            Change::Multiply => (*value - 1.0, 2),
        };
        // Adding fails while the player has the modifier, also one that nothing here recorded.
        // Removing one that is not there would fail as well.
        if before.is_some() || lent::has_modifier(ctx, player, key, id(attribute.change)) {
            let _ = entity.remove_modifier(key, id(attribute.change));
        }
        if let Err(e) = entity.add_modifier(key, id(attribute.change), amount, operation) {
            crate::core::util::failed("an attribute", &e);
        }
    }
    wanted
}

/// Removes every modifier this plugin may have left on a player.
pub fn clear(ctx: &Ctx<'_>, player: Uuid, keys: &Keys) {
    let entity = ctx.entity(player);
    for key in keys.0.iter().flatten() {
        let _ = entity.remove_modifier(*key, ADD_ID);
        let _ = entity.remove_modifier(*key, MULTIPLY_ID);
    }
}

fn id(change: Change) -> &'static str {
    match change {
        Change::Add => ADD_ID,
        Change::Multiply => MULTIPLY_ID,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals() {
        let speed = Attribute::named("movement_speed", Change::Multiply).unwrap();
        let health = Attribute::named("minecraft:max_health", Change::Add).unwrap();
        let mut totals = Totals::new();
        accumulate(&mut totals, speed, 1.5);
        accumulate(&mut totals, health, 4.0);
        accumulate(&mut totals, speed, 2.0);
        accumulate(&mut totals, health, 2.0);
        assert_eq!(totals, [(speed, 3.0), (health, 6.0)]);
        assert_eq!(Attribute::named("nope", Change::Add), None);
    }
}
