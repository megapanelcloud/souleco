//! Telling the server about recipes: it shows them in the recipe book and cooks, cuts, smiths and
//! brews by them.

use soulshale_plugin::abi::recipes as raw_recipes;
use soulshale_plugin::abi::recipes::{
    PatternKey, RecipeChoice, RecipeIngredient, choice_kind, recipe_category,
};
use soulshale_plugin::abi::{Items, Str};
use soulshale_plugin::prelude::*;
use soulshale_plugin::raw;

use crate::items::recipe::{Part, Recipe, Want};

/// The persistent data key of stacks that only stand in the recipe book.
const SHOWN_KEY: &str = "souleco:shown";

/// The symbols of a pattern, one for each slot.
const SYMBOLS: [&str; 9] = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];

/// What a recipe besides crafting has.
#[derive(Clone, Copy, Debug)]
pub struct Cooking {
    /// One of the recipe types of the server.
    pub kind: u32,
    /// The experience it gives.
    pub xp: f32,
    /// The ticks it takes.
    pub ticks: i32,
}

/// An ingredient as kind and name. The server tests custom items by all their components.
fn choice(part: &Part, only_shown: bool) -> Result<(u32, String)> {
    if only_shown {
        // Something nobody has, so that the server never crafts it with too few items.
        let stack = part.shown.try_clone()?;
        stack.put_data(SHOWN_KEY, true)?;
        let most = stack.component("minecraft:max_stack_size").ok().and_then(|n| n.parse().ok());
        stack.set_count(part.amount.min(most.unwrap_or(64)))?;
        return Ok((choice_kind::STACK, stack.to_snbt()?));
    }
    Ok(match &part.want {
        Want::Plain(kind) | Want::Any(kind) => (choice_kind::ITEM, kind.name()?),
        Want::Tag(name, _) => (choice_kind::TAG, name.clone()),
        Want::Custom(_) | Want::Exact(_) => (choice_kind::STACK, part.shown.to_snbt()?),
    })
}

/// Adds a crafting recipe.
pub fn crafting(recipe: &Recipe) -> Result<()> {
    let only_shown = !recipe.is_simple();
    let names: Vec<Option<(u32, String)>> = recipe
        .parts
        .iter()
        .map(|p| p.as_ref().map(|p| choice(p, only_shown)).transpose())
        .collect::<Result<_>>()?;
    let choices: Vec<Option<[RecipeChoice; 1]>> = names
        .iter()
        .map(|n| n.as_ref().map(|(kind, name)| [RecipeChoice { kind: *kind, key: Str::new(name) }]))
        .collect();
    let ingredient = |c: &[RecipeChoice; 1]| RecipeIngredient { choices: Items::new(c) };
    if recipe.shapeless {
        let ingredients: Vec<RecipeIngredient> = choices.iter().flatten().map(ingredient).collect();
        return add(&recipe.key, &recipe.result, raw_recipes::recipe_type::SHAPELESS, |r| {
            r.ingredients = Items::new(&ingredients);
        });
    }
    let keys: Vec<PatternKey> = choices
        .iter()
        .zip(SYMBOLS)
        .filter_map(|(c, symbol)| {
            let symbol = symbol.chars().next().map_or(0, u32::from);
            Some(PatternKey { symbol, ingredient: ingredient(c.as_ref()?) })
        })
        .collect();
    let rows = pattern(&choices.iter().map(Option::is_some).collect::<Vec<_>>());
    let rows: Vec<Str> = rows.iter().map(|r| Str::new(r)).collect();
    add(&recipe.key, &recipe.result, raw_recipes::recipe_type::SHAPED, |r| {
        r.pattern = Items::new(&rows);
        r.keys = Items::new(&keys);
    })
}

/// The rows of a pattern without empty ones around it.
fn pattern(filled: &[bool]) -> Vec<String> {
    let column = |x: usize| (0..3).any(|y| filled.get(y * 3 + x) == Some(&true));
    let row = |y: usize| (0..3).any(|x| filled.get(y * 3 + x) == Some(&true));
    let edges = |any: &dyn Fn(usize) -> bool| {
        let first = (0..3).find(|i| any(*i)).unwrap_or(0);
        first..=(0..3).rev().find(|i| any(*i)).unwrap_or(0)
    };
    edges(&row)
        .map(|y| {
            edges(&column)
                .map(|x| match (filled.get(y * 3 + x), SYMBOLS.get(y * 3 + x)) {
                    (Some(true), Some(symbol)) => *symbol,
                    _ => " ",
                })
                .collect()
        })
        .collect()
}

/// Adds a recipe of another workstation. With `exact`, ordinary ingredients must have no
/// components of their own: nothing can test a brewing stand's items later.
pub fn station(key: &str, parts: &[&Part], result: &ItemStack, exact: bool, cooking: Cooking) -> Result<()> {
    let names = parts
        .iter()
        .map(|p| match p.want {
            Want::Plain(_) if exact => Ok((choice_kind::STACK, p.shown.to_snbt()?)),
            _ => choice(p, false),
        })
        .collect::<Result<Vec<_>>>()?;
    let choices: Vec<[RecipeChoice; 1]> =
        names.iter().map(|(kind, name)| [RecipeChoice { kind: *kind, key: Str::new(name) }]).collect();
    let ingredients: Vec<RecipeIngredient> =
        choices.iter().map(|c| RecipeIngredient { choices: Items::new(c) }).collect();
    add(key, result, cooking.kind, |r| {
        r.ingredients = Items::new(&ingredients);
        r.experience = cooking.xp;
        r.cooking_time = cooking.ticks;
    })
}

fn add(key: &str, result: &ItemStack, kind: u32, fill: impl FnOnce(&mut raw_recipes::Recipe)) -> Result<()> {
    let mut recipe = raw_recipes::Recipe {
        size: soulshale_plugin::record_size::<raw_recipes::Recipe>(),
        key: Str::new(key),
        recipe_type: kind,
        category: recipe_category::MISC,
        group: Str::EMPTY,
        result: result.handle(),
        pattern: Items::EMPTY,
        keys: Items::EMPTY,
        ingredients: Items::EMPTY,
        experience: 0.0,
        cooking_time: 0,
        show_notification: soulshale_plugin::abi::Bool::from(false),
        trim_pattern: Str::EMPTY,
    };
    fill(&mut recipe);
    raw::recipes::add(&recipe).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_have_no_empty_edges() {
        let p = |text: &str| pattern(&text.chars().map(|c| c != '.').collect::<Vec<_>>());
        assert_eq!(p(".x..x..x."), ["b", "e", "h"]);
        assert_eq!(p(".x.xxx.x."), [" b ", "def", " h "]);
        assert_eq!(p("xx......."), ["ab"]);
        assert_eq!(p("x.x......"), ["a c"]);
    }
}
