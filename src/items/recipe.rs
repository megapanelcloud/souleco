//! Crafting recipes: what an ingredient accepts and whether a grid holds a recipe.
//!
//! The server knows the recipes, too, so that the recipe book shows them. What a grid really makes
//! is decided here, because the server cannot test for custom items or amounts.

use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::raw;

use crate::core::lookup::{CustomItems, Entry, ItemSpec, tag_keys};
use crate::items::update::id_of;

/// What goes into a slot.
#[derive(Debug)]
pub enum Want {
    /// The ordinary item of a material.
    Plain(Key),
    /// A material, custom or not (`*iron_sword`).
    Any(Key),
    /// The ordinary items of a tag.
    Tag(String, Box<[Key]>),
    /// A custom item by its full id.
    Custom(Box<str>),
    /// An item with exactly these components (`diamond_sword sharpness:5`).
    Exact(Key),
}

/// An ingredient.
#[derive(Debug)]
pub struct Part {
    /// What it accepts.
    pub want: Want,
    /// How many of it.
    pub amount: u32,
    /// One of it, for the recipe book.
    pub shown: ItemStack,
}

/// A stack in a grid.
#[derive(Debug)]
pub struct Cell {
    /// Its material.
    pub kind: Key,
    /// How many.
    pub count: u32,
    /// The full id of a custom item.
    pub custom: Option<Box<str>>,
    /// The stack.
    pub stack: ItemStack,
}

impl Cell {
    /// Reads a stack; `None` for an empty one.
    #[must_use]
    pub fn of(stack: ItemStack) -> Option<Cell> {
        if stack.is_empty() {
            return None;
        }
        let kind = stack.kind().ok()?;
        let count = stack.count().ok().filter(|c| *c > 0)?;
        let custom = match crate::core::lookup::custom_id(stack.handle()) {
            Some(id) => Some(id),
            None => id_of(stack.handle()).map(|id| format!("ecoitems:{id}")),
        };
        Some(Cell { kind, count, custom: custom.map(Into::into), stack })
    }
}

impl Part {
    /// Reads an ingredient: an item string, `#tag` or empty for nothing. The first alternative that
    /// exists counts.
    pub fn parse(text: &str, items: &CustomItems) -> Result<Option<Part>, String> {
        let text = text.trim();
        if let Some(tag) = text.strip_prefix('#') {
            let mut words = tag.split_whitespace();
            let name = words.next().unwrap_or("");
            let name = name.strip_prefix("items_").unwrap_or(name);
            let amount = words.next().and_then(|n| n.parse().ok()).unwrap_or(1).clamp(1, 99);
            let keys = tag_keys("minecraft:item", name)?;
            let first = *keys.first().ok_or_else(|| format!("the tag #{name} is empty"))?;
            let shown = ItemStack::new(first, 1).map_err(|e| e.to_string())?;
            let want = Want::Tag(crate::core::util::namespaced(name), keys.into());
            return Ok(Some(Part { want, amount, shown }));
        }
        let spec = ItemSpec::parse(text)?;
        if spec.is_empty() {
            return Ok(None);
        }
        let missing = || format!("the item `{text}` does not exist");
        let entry = spec.entry(items).ok_or_else(missing)?;
        let shown = spec.build(items).ok_or_else(missing)?;
        shown.set_count(1).map_err(|e| e.to_string())?;
        let kind = shown.kind().map_err(|e| e.to_string())?;
        Ok(Some(Part { want: Self::want(entry, kind), amount: entry.amount, shown }))
    }

    fn want(entry: &Entry, kind: Key) -> Want {
        if entry.id.0 != "minecraft" {
            Want::Custom(format!("{}:{}", entry.id.0, entry.id.1).into())
        } else if entry.wildcard {
            Want::Any(kind)
        } else if entry.enchants.is_empty() && entry.args.is_empty() && entry.flags.is_empty() {
            Want::Plain(kind)
        } else {
            Want::Exact(kind)
        }
    }

    /// Whether a stack is this, whatever its amount.
    #[must_use]
    pub fn is(&self, cell: &Cell) -> bool {
        match &self.want {
            Want::Plain(kind) => cell.custom.is_none() && cell.kind == *kind,
            Want::Any(kind) => cell.kind == *kind,
            Want::Tag(_, kinds) => cell.custom.is_none() && kinds.contains(&cell.kind),
            Want::Custom(id) => cell.custom.as_ref() == Some(id),
            Want::Exact(kind) => cell.kind == *kind && cell.stack.same(&self.shown).unwrap_or(false),
        }
    }

    /// Whether a stack is enough of this.
    #[must_use]
    pub fn accepts(&self, cell: &Cell) -> bool {
        cell.count >= self.amount && self.is(cell)
    }
}

/// Which part of a recipe lies in each slot of a grid.
pub type Laid = Vec<Option<usize>>;

/// A crafting recipe.
#[derive(Debug)]
pub struct Recipe {
    /// Its key at the server.
    pub key: String,
    /// The parts, three rows of three; in any order when shapeless.
    pub parts: Vec<Option<Part>>,
    /// Whether the places do not matter.
    pub shapeless: bool,
    /// What it makes.
    pub result: ItemStack,
    /// Who may craft it.
    pub permission: Option<String>,
}

impl Recipe {
    /// How many slots it fills.
    #[must_use]
    pub fn filled(&self) -> usize {
        self.parts.iter().flatten().count()
    }

    /// How many items it takes.
    #[must_use]
    pub fn weight(&self) -> u32 {
        self.parts.iter().flatten().map(|p| p.amount).sum()
    }

    /// Whether the server can craft it on its own: it takes one item of each slot.
    #[must_use]
    pub fn is_simple(&self) -> bool {
        self.parts.iter().flatten().all(|p| p.amount == 1)
    }

    /// Finds the recipe in a grid of `width` columns.
    #[must_use]
    pub fn find(&self, grid: &[Option<Cell>], width: usize) -> Option<Laid> {
        let fits = |part: usize, slot: usize| match (self.parts.get(part), grid.get(slot)) {
            (Some(Some(part)), Some(Some(cell))) => part.accepts(cell),
            _ => false,
        };
        let filled: Vec<bool> = grid.iter().map(Option::is_some).collect();
        let parts: Vec<bool> = self.parts.iter().map(Option::is_some).collect();
        if self.shapeless {
            unordered(&parts, &filled, &fits)
        } else {
            shaped(&parts, 3, &filled, width, &fits)
        }
    }
}

/// The columns and rows with something in them: left, top, width and height.
fn bounds(filled: &[bool], width: usize) -> Option<(usize, usize, usize, usize)> {
    let at = || filled.iter().enumerate().filter(|(_, f)| **f).map(|(i, _)| (i % width, i / width));
    let (left, top) = (at().map(|p| p.0).min()?, at().map(|p| p.1).min()?);
    let (right, bottom) = (at().map(|p| p.0).max()?, at().map(|p| p.1).max()?);
    Some((left, top, right - left + 1, bottom - top + 1))
}

/// Lays a pattern over a grid wherever both have the same outline, also mirrored as the game does.
fn shaped(
    parts: &[bool],
    parts_width: usize,
    grid: &[bool],
    width: usize,
    fits: &dyn Fn(usize, usize) -> bool,
) -> Option<Laid> {
    let (left, top, w, h) = bounds(parts, parts_width)?;
    let (grid_left, grid_top, grid_w, grid_h) = bounds(grid, width)?;
    if (w, h) != (grid_w, grid_h) {
        return None;
    }
    'sides: for mirrored in [false, true] {
        let mut laid = vec![None; grid.len()];
        for y in 0..h {
            for x in 0..w {
                let part = (top + y) * parts_width + left + if mirrored { w - 1 - x } else { x };
                let slot = (grid_top + y) * width + grid_left + x;
                match (parts[part], grid[slot]) {
                    (false, false) => {}
                    (true, true) if fits(part, slot) => laid[slot] = Some(part),
                    _ => continue 'sides,
                }
            }
        }
        return Some(laid);
    }
    None
}

/// Gives every part a slot of its own, in any order.
fn unordered(parts: &[bool], grid: &[bool], fits: &dyn Fn(usize, usize) -> bool) -> Option<Laid> {
    fn next(parts: &[usize], slots: &[usize], laid: &mut Laid, fits: &dyn Fn(usize, usize) -> bool) -> bool {
        let Some((part, rest)) = parts.split_first() else {
            return true;
        };
        for slot in slots {
            if laid[*slot].is_none() && fits(*part, *slot) {
                laid[*slot] = Some(*part);
                if next(rest, slots, laid, fits) {
                    return true;
                }
                laid[*slot] = None;
            }
        }
        false
    }
    let set =
        |list: &[bool]| list.iter().enumerate().filter(|(_, f)| **f).map(|(i, _)| i).collect::<Vec<_>>();
    let (parts, slots) = (set(parts), set(grid));
    if parts.is_empty() || parts.len() != slots.len() {
        return None;
    }
    let mut laid = vec![None; grid.len()];
    next(&parts, &slots, &mut laid, fits).then_some(laid)
}

/// The loaded crafting recipes by the number of slots they fill.
#[derive(Default)]
pub struct Recipes([Vec<Arc<Recipe>>; 10]);

impl Recipes {
    /// Sorts recipes in. Of two that a grid holds, the one that takes more items wins.
    #[must_use]
    pub fn new(all: Vec<Recipe>) -> Recipes {
        let mut out = Recipes::default();
        for recipe in all {
            if let Some(list) = out.0.get_mut(recipe.filled()) {
                list.push(Arc::new(recipe));
            }
        }
        for list in &mut out.0 {
            list.sort_by_key(|r| std::cmp::Reverse(r.weight()));
        }
        out
    }

    /// Every recipe.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Recipe>> {
        self.0.iter().flatten()
    }

    /// The recipe a grid holds that `may` be crafted.
    pub fn find(
        &self,
        grid: &[Option<Cell>],
        width: usize,
        may: impl Fn(&Recipe) -> bool,
    ) -> Option<(&Arc<Recipe>, Laid)> {
        let filled = grid.iter().flatten().count();
        self.0
            .get(filled)?
            .iter()
            .find_map(|recipe| recipe.find(grid, width).filter(|_| may(recipe)).map(|laid| (recipe, laid)))
    }
}

/// Whether a player may make something.
#[must_use]
pub fn allowed(player: Uuid, permission: Option<&str>) -> bool {
    permission.is_none_or(|node| raw::commands::has_permission(player, node).unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters of a grid as filled slots.
    fn filled(text: &str) -> Vec<bool> {
        text.chars().map(|c| c != '.').collect()
    }

    fn same<'a>(parts: &'a str, grid: &'a str) -> impl Fn(usize, usize) -> bool + 'a {
        |p, s| parts.as_bytes()[p] == grid.as_bytes()[s]
    }

    fn lay(parts: &str, grid: &str, width: usize) -> Option<Laid> {
        shaped(&filled(parts), 3, &filled(grid), width, &same(parts, grid))
    }

    #[test]
    fn shaped_recipes_move_and_mirror() {
        let sword = ".a..a..s.";
        assert!(lay(sword, ".a..a..s.", 3).is_some());
        assert!(lay(sword, "a..a..s..", 3).is_some(), "another column");
        assert!(lay(sword, ".a..s..a.", 3).is_none(), "another order");
        assert!(lay(sword, "aa.aa.ss.", 3).is_none(), "something beside it");
        assert!(lay("aa.a.....", "aa.a.....", 3).is_some());
        let mirrored = lay("ab.a.....", ".ba..a...", 3);
        assert_eq!(mirrored, Some(vec![None, Some(1), Some(0), None, None, Some(3), None, None, None]));
        assert!(lay("ab.......", "ab..", 2).is_some(), "a grid of two by two");
        assert!(lay("a........", ".........", 3).is_none());
    }

    #[test]
    fn shapeless_recipes_need_every_part_once() {
        let find = |parts: &str, grid: &str, fits: &dyn Fn(usize, usize) -> bool| {
            unordered(&filled(parts), &filled(grid), fits)
        };
        assert!(find("abc", "c.b.....a", &same("abc", "c.b.....a")).is_some());
        assert!(find("abc", "ccb", &same("abc", "ccb")).is_none());
        assert!(find("ab", "abb", &same("ab", "abb")).is_none(), "one too many");
        // The first part fits both slots, the second only the first slot.
        let picky = |p: usize, s: usize| p == 0 || s == 0;
        assert_eq!(find("ab", "xx", &picky), Some(vec![Some(1), Some(0)]));
    }
}
