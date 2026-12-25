//! A recipe as the server takes it.

use super::*;
use crate::core::lent;

/// The choice for an ingredient; `None` when the item does not exist.
pub(super) fn choice(spec: &ItemSpec, items: &CustomItems) -> Result<Option<Choice>> {
    let Some(entry) = spec.entry(items) else {
        return Ok(None);
    };
    let plain = entry.id.0 == "minecraft"
        && entry.enchants.is_empty()
        && entry.args.is_empty()
        && entry.flags.is_empty();
    if plain {
        let text = format!("minecraft:{}", entry.id.1);
        return Ok(Some(Choice { kind: choice_kind::ITEM, text, custom: false }));
    }
    let Some(stack) = spec.build(items) else {
        return Ok(None);
    };
    stack.set_count(1)?;
    let custom = custom_id(stack.handle()).is_some();
    Ok(Some(Choice { kind: choice_kind::STACK, text: stack.to_snbt()?, custom }))
}

/// A recipe with its ingredients looked up, ready for the server.
pub(super) struct Ready {
    /// The distinct ingredients.
    pub(super) choices: Vec<Choice>,
    /// The slots, each an index into `choices`.
    pub(super) slots: Vec<Option<usize>>,
    pub(super) shapeless: bool,
}

impl Ready {
    pub(super) fn new(recipe: &Recipe, items: &CustomItems) -> Result<Ready, String> {
        let (specs, shapeless) = match &recipe.shape {
            Shape::Shaped(specs) => (specs, false),
            Shape::Shapeless(specs) => (specs, true),
        };
        let mut ready = Ready { choices: Vec::new(), slots: Vec::new(), shapeless };
        for spec in specs {
            if spec.is_empty() {
                ready.slots.push(None);
                continue;
            }
            if spec.entry(items).is_some_and(|e| e.amount > 1) {
                return Err("a recipe slot takes one item, amounts are not supported".to_owned());
            }
            let found = choice(spec, items).map_err(|e| e.to_string())?;
            let Some(found) = found else {
                let names: Vec<_> = spec.entries().iter().map(|e| format!("{}:{}", e.id.0, e.id.1)).collect();
                return Err(format!("there is no item `{}`", names.join(" ? ")));
            };
            let known = ready.choices.iter().position(|c| *c == found);
            let index = known.unwrap_or_else(|| {
                ready.choices.push(found);
                ready.choices.len() - 1
            });
            ready.slots.push(Some(index));
        }
        Ok(ready)
    }

    /// The rows of a shaped recipe without its empty borders, so that a small recipe fits
    /// anywhere in the grid.
    pub(super) fn rows(&self) -> Vec<String> {
        let at = |row: usize, column: usize| self.slots.get(row * 3 + column).copied().flatten();
        let used_rows: Vec<usize> = (0..3).filter(|r| (0..3).any(|c| at(*r, c).is_some())).collect();
        let used_columns: Vec<usize> = (0..3).filter(|c| (0..3).any(|r| at(r, *c).is_some())).collect();
        let span = |used: &[usize]| match (used.first(), used.last()) {
            (Some(first), Some(last)) => *first..*last + 1,
            _ => 0..0,
        };
        span(&used_rows)
            .map(|r| span(&used_columns).map(|c| at(r, c).map_or(' ', symbol)).collect())
            .collect()
    }

    pub(super) fn rule(&self, permission: Option<String>) -> Rule {
        let used = || self.slots.iter().flatten();
        let custom = used().filter(|i| self.choices.get(**i).is_some_and(|c| c.custom)).count();
        Rule { permission, parts: used().count(), custom }
    }

    /// Everything that makes the recipe what it is, as a text to compare.
    pub(super) fn print(&self, result: &ItemStack) -> Result<String> {
        let mut out = result.to_snbt()?;
        let _ = write!(out, "\n{}\n{:?}", self.shapeless, self.slots);
        for Choice { kind, text, .. } in &self.choices {
            let _ = write!(out, "\n{kind} {text}");
        }
        Ok(out)
    }

    pub(super) fn add(&self, key: &str, result: &ItemStack) -> Result<bool> {
        let choices: Vec<[RecipeChoice; 1]> = self
            .choices
            .iter()
            .map(|c| [RecipeChoice { kind: c.kind, key: abi::Str::new(&c.text) }])
            .collect();
        let ingredient = |i: usize| choices.get(i).map(|c| RecipeIngredient { choices: abi::Items::new(c) });
        let rows = if self.shapeless { Vec::new() } else { self.rows() };
        let pattern: Vec<abi::Str> = rows.iter().map(|r| abi::Str::new(r)).collect();
        let keys: Vec<PatternKey> = if self.shapeless {
            Vec::new()
        } else {
            (0..choices.len())
                .filter_map(|i| Some(PatternKey { symbol: u32::from(symbol(i)), ingredient: ingredient(i)? }))
                .collect()
        };
        let ingredients: Vec<RecipeIngredient> = if self.shapeless {
            self.slots.iter().flatten().filter_map(|i| ingredient(*i)).collect()
        } else {
            Vec::new()
        };
        lent::add_recipe(&abi::recipes::Recipe {
            size: abi::size_of::<abi::recipes::Recipe>(),
            key: abi::Str::new(key),
            recipe_type: if self.shapeless { recipe_type::SHAPELESS } else { recipe_type::SHAPED },
            category: recipe_category::MISC,
            group: abi::Str::EMPTY,
            result: result.handle(),
            pattern: abi::Items::new(&pattern),
            keys: abi::Items::new(&keys),
            ingredients: abi::Items::new(&ingredients),
            experience: 0.0,
            cooking_time: 0,
            show_notification: abi::Bool::from(false),
            trim_pattern: abi::Str::EMPTY,
        })
    }
}

/// The letter of an ingredient in a pattern.
pub(super) fn symbol(index: usize) -> char {
    u8::try_from(index).map_or('?', |i| char::from(b'A' + i.min(25)))
}
