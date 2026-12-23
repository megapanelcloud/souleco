//! The only place with unsafe code: reading the strings and lists the server lends to a callback
//! where the SDK has no safe view of the record (recipes, world names, attribute modifiers).

#![allow(unsafe_code)]

use soulshale_plugin::abi::recipes::{RecipeChoice, RecipeIngredient, choice_kind, recipe_type};
use soulshale_plugin::{Ctx, Key, Uuid, raw};

use crate::core::util::FastMap;

/// Whether `player` has the modifier `id` on `attribute`.
#[must_use]
pub fn has_modifier(ctx: &Ctx<'_>, player: Uuid, attribute: Key, id: &str) -> bool {
    let mut found = false;
    let _ = raw::entities::modifiers(ctx, player, attribute.raw(), &mut |m| {
        // SAFETY: the server's string is valid while it hands the modifier over.
        found |= unsafe { m.id.to_str() } == Some(id);
    });
    found
}

/// What a furnace makes of an item.
#[derive(Clone, Copy, Debug)]
pub struct Smelted {
    /// The result.
    pub item: Key,
    /// How many.
    pub count: u32,
    /// The experience per item.
    pub xp: f32,
}

/// The smelting recipes with a single item or an item tag as ingredient, by ingredient.
#[must_use]
pub fn smelting_recipes() -> FastMap<Key, Smelted> {
    let mut out = FastMap::default();
    let Ok(ids) = raw::strings(|sink| raw::recipes::list(sink)) else {
        return out;
    };
    for id in ids {
        let _ = raw::recipes::info(&id, &mut |recipe| {
            if recipe.recipe_type != recipe_type::SMELTING {
                return;
            }
            let result = crate::core::lookup::lent(recipe.result);
            let (Ok(item), Ok(count)) = (result.kind(), result.count()) else {
                return;
            };
            let smelted = Smelted { item, count, xp: recipe.experience };
            // SAFETY: the record and everything it points to are valid during this callback, and
            // nothing borrowed leaves it.
            let ingredients: &[RecipeIngredient] = unsafe { recipe.ingredients.as_slice() };
            for ingredient in ingredients {
                // SAFETY: as above.
                let choices: &[RecipeChoice] = unsafe { ingredient.choices.as_slice() };
                for choice in choices {
                    // SAFETY: as above.
                    let Some(name) = (unsafe { choice.key.to_str() }) else {
                        continue;
                    };
                    match choice.kind {
                        choice_kind::ITEM => {
                            if let Ok(key) = Key::of(name) {
                                out.insert(key, smelted);
                            }
                        }
                        choice_kind::TAG => {
                            for key in
                                crate::core::lookup::tag_keys("minecraft:item", name).unwrap_or_default()
                            {
                                out.insert(key, smelted);
                            }
                        }
                        _ => {}
                    }
                }
            }
        });
    }
    out
}
