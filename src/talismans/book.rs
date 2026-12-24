//! The loaded talismans: their items, effects and lines (`archery_1` to `archery_3`).

use crate::core::i18n;
use std::sync::Arc;

use soulshale_plugin::prelude::*;

use crate::core::files::Definition;
use crate::core::lookup::{self, ItemSpec};
use crate::core::recipes::{Recipe, Shape};
use crate::core::text;
use crate::core::util::{FastMap, FastSet};
use crate::engine::holder::Holder;
use crate::module::Reload;
use crate::talismans::NAMESPACE;

/// The place of a talisman in [`Book::all`].
pub type Index = u16;

/// A talisman.
pub struct Talisman {
    /// Its id.
    pub id: Box<str>,
    /// Its configured name.
    pub name: Box<str>,
    /// Its effects.
    pub holder: Arc<Holder>,
    /// The item every copy is made from.
    pub item: ItemStack,
    /// The next lower level of its line.
    pub lower: Option<Index>,
    /// Its level: 1 for the lowest of a line.
    pub level: u16,
}

/// All talismans of the configuration.
#[derive(Default)]
pub struct Book {
    all: Vec<Talisman>,
    ids: FastMap<Box<str>, Index>,
    holders: FastMap<u32, Index>,
    /// The item types talismans are made of, the first test of every item.
    pub kinds: FastSet<Key>,
}

/// A definition that could be read.
struct Draft {
    id: String,
    at: String,
    name: String,
    holder: Arc<Holder>,
    item: ItemStack,
    kind: Key,
    lower: Option<String>,
}

/// Makes the item of a talisman.
fn item(
    id: &str,
    spec: &str,
    name: &str,
    r: &Reload<'_, '_>,
    lore: &[String],
) -> std::result::Result<ItemStack, String> {
    let spec = ItemSpec::parse(spec)?;
    let stack = spec.build(&r.compiler.engine.items).ok_or("there is no such item")?;
    let language = i18n::items();
    let lore = lore.iter().map(|l| text::item(&language.tr(l)));
    let meta = ItemMeta::new().name(text::item(&language.tr(name))).lore(lore);
    let made = stack.with(&meta).and_then(|stack| {
        stack.set_count(1)?;
        lookup::mark(&stack, &format!("{NAMESPACE}:{id}"))?;
        Ok(stack)
    });
    made.map_err(|e| e.to_string())
}

/// Reads the recipe of a definition, if it can be crafted.
fn recipe(def: &Definition, item: &ItemStack) -> std::result::Result<Option<Recipe>, String> {
    if !def.node.bool_or("craftable", false) {
        return Ok(None);
    }
    let shape = Shape::parse(&def.node.get("recipe").strings(), def.node.bool_or("shapeless", false))?;
    let permission = ["crafting-permission", "recipe-permission"]
        .iter()
        .find_map(|key| def.node.get(key).text())
        .filter(|node| !node.trim().is_empty());
    let result = item.try_clone().map_err(|e| e.to_string())?;
    Ok(Some(Recipe { id: def.id.clone(), shape, result, permission }))
}

impl Book {
    /// Reads the definitions; the recipes wait until the items of all modules are known.
    pub fn read(defs: &[Definition], r: &mut Reload<'_, '_>) -> (Book, Vec<Recipe>) {
        let mut drafts = Vec::new();
        let mut recipes = Vec::new();
        for def in defs.iter().take(usize::from(Index::MAX)) {
            let name = def.node.str_or("name", &def.id);
            let lore = def.node.get("description").strings();
            let made = item(&def.id, &def.node.str_or("item", ""), &name, r, &lore)
                .and_then(|stack| Ok((stack.kind().map_err(|e| e.to_string())?, stack)));
            let (kind, item) = match made {
                Ok(made) => made,
                Err(problem) => {
                    r.compiler.note(&def.path, format_args!("`item`: {problem}; skipped"));
                    continue;
                }
            };
            match recipe(def, &item) {
                Ok(found) => recipes.extend(found),
                Err(problem) => r.compiler.note(&def.path, format_args!("`recipe`: {problem}")),
            }
            let holder = r.holder(&format!("{NAMESPACE}:{}", def.id), &def.path, &def.node);
            let lower = def.node.get("higherLevelOf").text().filter(|l| !l.trim().is_empty());
            drafts.push(Draft {
                id: def.id.clone(),
                at: def.path.clone(),
                name,
                holder,
                item,
                kind,
                lower: lower.map(|l| l.trim().to_ascii_lowercase()),
            });
        }
        let ids: Vec<&str> = drafts.iter().map(|d| d.id.as_str()).collect();
        let mut lower = Vec::with_capacity(drafts.len());
        for draft in &drafts {
            let found = draft.lower.as_deref().map(|l| ids.iter().position(|id| *id == l));
            if found == Some(None) {
                r.compiler.note(&draft.at, "`higherLevelOf` names a talisman that does not exist");
            }
            lower.push(found.flatten().and_then(|i| Index::try_from(i).ok()));
        }
        for broken in break_circles(&mut lower) {
            if let Some(draft) = drafts.get(usize::from(broken)) {
                r.compiler.note(&draft.at, "`higherLevelOf` goes round in a circle; ignored");
            }
        }
        let mut book = Book::default();
        for (i, draft) in (0..).zip(drafts) {
            book.ids.insert(draft.id.as_str().into(), i);
            book.holders.insert(draft.holder.uid, i);
            book.kinds.insert(draft.kind);
            book.all.push(Talisman {
                id: draft.id.into(),
                name: draft.name.into(),
                holder: draft.holder,
                item: draft.item,
                lower: lower.get(usize::from(i)).copied().flatten(),
                level: level(&lower, i),
            });
        }
        (book, recipes)
    }

    /// Every talisman, sorted by id.
    #[must_use]
    pub fn all(&self) -> &[Talisman] {
        &self.all
    }

    /// Whether there is none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// A talisman by id.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<&Talisman> {
        self.all.get(usize::from(*self.ids.get(id)?))
    }

    /// The talisman a holder belongs to; `None` for one of an earlier configuration.
    #[must_use]
    pub fn of_holder(&self, uid: u32) -> Option<Index> {
        self.holders.get(&uid).copied()
    }

    /// Which of the talismans found work, as places in `found`: each once and at most `limit`
    /// in the order found, then without the lower levels of a line whose higher one is there.
    #[must_use]
    pub fn working(&self, found: &[Index], limit: usize, top_only: bool) -> Vec<usize> {
        let lower = |i: Index| self.all.get(usize::from(i)).and_then(|t| t.lower);
        working(found, limit, top_only, lower)
    }
}

fn working(
    found: &[Index],
    limit: usize,
    top_only: bool,
    lower: impl Fn(Index) -> Option<Index>,
) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::with_capacity(found.len().min(limit));
    let mut seen: FastSet<Index> = FastSet::default();
    for (place, talisman) in found.iter().enumerate() {
        if seen.len() >= limit {
            break;
        }
        if seen.insert(*talisman) {
            out.push(place);
        }
    }
    if top_only {
        let mut beaten: FastSet<Index> = FastSet::default();
        for talisman in &seen {
            let mut next = lower(*talisman);
            // Lines have no circles, and one that is beaten already has beaten the rest.
            while let Some(l) = next.filter(|l| beaten.insert(*l)) {
                next = lower(l);
            }
        }
        out.retain(|place| found.get(*place).is_some_and(|t| !beaten.contains(t)));
    }
    out
}

/// Cuts lines that lead back to themselves and tells where.
fn break_circles(lower: &mut [Option<Index>]) -> Vec<Index> {
    let mut broken = Vec::new();
    for start in 0..lower.len() {
        let mut at = start;
        for _ in 0..=lower.len() {
            let Some(next) = lower.get(at).copied().flatten() else {
                break;
            };
            if usize::from(next) == start {
                if let Some(cut) = lower.get_mut(start) {
                    *cut = None;
                }
                broken.extend(Index::try_from(start));
                break;
            }
            at = usize::from(next);
        }
    }
    broken
}

fn level(lower: &[Option<Index>], of: Index) -> u16 {
    let mut level = 1;
    let mut at = of;
    while let Some(next) = lower.get(usize::from(at)).copied().flatten() {
        level += 1;
        at = next;
        if usize::from(level) > lower.len() {
            break;
        }
    }
    level
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0 < 1 < 2 is a line, 3 stands alone, 4 < 5 is another line.
    const LOWER: [Option<Index>; 6] = [None, Some(0), Some(1), None, None, Some(4)];

    fn pick(found: &[Index], limit: usize, top_only: bool) -> Vec<Index> {
        let lower = |i: Index| LOWER[usize::from(i)];
        working(found, limit, top_only, lower).into_iter().map(|p| found[p]).collect()
    }

    #[test]
    fn each_talisman_counts_once() {
        assert_eq!(pick(&[3, 3, 0, 3, 0], 54, true), [3, 0]);
        assert_eq!(working(&[3, 3, 0], 54, true, |_| None), [0, 2]);
        assert!(pick(&[], 54, true).is_empty());
    }

    #[test]
    fn only_the_best_level_of_a_line() {
        assert_eq!(pick(&[0, 1, 2, 3], 54, true), [2, 3]);
        // A level that is missing in between does not matter.
        assert_eq!(pick(&[2, 0, 5, 4], 54, true), [2, 5]);
        assert_eq!(pick(&[0, 1, 2, 3], 54, false), [0, 1, 2, 3]);
    }

    #[test]
    fn the_limit_counts_before_levels() {
        assert_eq!(pick(&[0, 0, 1, 3, 4], 2, true), [1]);
        assert_eq!(pick(&[0, 3, 2], 2, true), [0, 3]);
        assert!(pick(&[0, 3], 0, true).is_empty());
    }

    #[test]
    fn lines() {
        assert_eq!([0, 1, 2, 3, 5].map(|i| level(&LOWER, i)), [1, 2, 3, 1, 2]);
        let mut round = [Some(1), Some(2), Some(0), Some(0), Some(4)];
        assert_eq!(break_circles(&mut round), [0, 4]);
        assert_eq!(round, [None, Some(2), Some(0), Some(0), None]);
        assert_eq!(level(&round, 1), 3);
        assert!(break_circles(&mut LOWER.clone()).is_empty());
    }
}
