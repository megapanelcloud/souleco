//! Crafting recipes of custom items.
//!
//! The server's own recipe manager does the crafting. An ingredient that is more than a plain
//! item is registered as an exact stack, so a plain head never passes for a talisman. Two things
//! the server cannot tell are decided here: whether the player has the permission of a recipe, and
//! that a custom item is not used up as the plain material it is made of.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, RwLock};

use soulshale_plugin::abi;
use soulshale_plugin::abi::events::craft_prepare;
use soulshale_plugin::abi::recipes::{
    PatternKey, RecipeChoice, RecipeIngredient, choice_kind, recipe_category, recipe_type,
};
use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, Subscription, raw};

use crate::core::lookup::{CustomItems, ItemSpec, custom_id};
use crate::core::rest::Switch;
use crate::core::util::{FastMap, lock, read, write};

mod ready;

use ready::Ready;

/// Where the ingredients go.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// Nine slots, row by row; an empty spec is an empty slot.
    Shaped(Vec<ItemSpec>),
    /// Up to nine ingredients in any order.
    Shapeless(Vec<ItemSpec>),
}

impl Shape {
    /// Reads a configured recipe: nine item strings, row by row, or up to nine in any order.
    pub fn parse(lines: &[String], shapeless: bool) -> Result<Shape, String> {
        if lines.len() > 9 || (!shapeless && lines.len() != 9) {
            return Err(format!("a recipe has 9 slots, not {}", lines.len()));
        }
        let mut specs = lines.iter().map(|l| ItemSpec::parse(l)).collect::<Result<Vec<_>, _>>()?;
        if specs.iter().all(ItemSpec::is_empty) {
            return Err("the recipe is empty".to_owned());
        }
        Ok(if shapeless {
            specs.retain(|s| !s.is_empty());
            Shape::Shapeless(specs)
        } else {
            Shape::Shaped(specs)
        })
    }
}

/// A recipe to register.
pub struct Recipe {
    /// Its id, unique in its group; `a-z`, `0-9` and `_`.
    pub id: String,
    /// The ingredients.
    pub shape: Shape,
    /// What it makes.
    pub result: ItemStack,
    /// Who may craft it; everyone without one.
    pub permission: Option<String>,
}

/// What an ingredient accepts.
#[derive(Clone, Debug, PartialEq)]
struct Choice {
    /// The kind of choice.
    kind: u32,
    /// Its text.
    text: String,
    /// Whether that is a custom item.
    custom: bool,
}

/// What must hold for a recipe besides what the server checks.
#[derive(Clone, Debug, Default, PartialEq)]
struct Rule {
    /// Who may craft it.
    permission: Option<String>,
    /// How many items lie in the grid.
    parts: usize,
    /// How many of them are custom items.
    custom: usize,
}

impl Rule {
    /// Whether an ordinary item belongs into the grid, for which a custom one could be laid.
    fn has_plain(&self) -> bool {
        self.custom < self.parts
    }

    /// Whether custom items lie only where the recipe asks for them. The server has found the
    /// recipe, so each custom ingredient is there; one more lies in the place of a plain one. All
    /// parts are in the first slots that are not empty, whatever the size of the grid.
    fn fits(&self, slots: impl Iterator<Item = Result<ItemStack>>) -> Result<bool> {
        let (mut parts, mut custom) = (0, 0);
        for stack in slots.take(9) {
            let stack = stack?;
            if !stack.is_empty() {
                parts += 1;
                custom += usize::from(custom_id(stack.handle()).is_some());
            }
            if parts == self.parts {
                break;
            }
        }
        Ok(custom <= self.custom)
    }
}

/// The recipes of the plugin, in one group per module.
#[derive(Default)]
pub struct Recipes {
    /// Group, id and what was registered, so that a reload touches only what changed.
    known: Mutex<FastMap<String, String>>,
    /// What must hold for a recipe, by its full id.
    rules: RwLock<FastMap<String, Arc<Rule>>>,
    handlers: Mutex<Vec<(Subscription, Switch)>>,
}

/// Takes the result of a crafting grid away.
fn clear(ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
    ctx.player(player).menu().set_slot(0, &ItemStack::from_handle(abi::item_stack::EMPTY))
}

/// The full id of a recipe.
fn full(group: &str, id: &str) -> String {
    format!("{}:{group}/{id}", env!("CARGO_PKG_NAME"))
}

impl Recipes {
    /// Registers the handlers, resting until a recipe needs them.
    pub fn register<P: ConcurrentPlugin>(
        load: &mut Load<P, Concurrent>,
        recipes: &Arc<Recipes>,
    ) -> Result<()> {
        let (prepare, take, crafter) = (Switch::default(), Switch::default(), Switch::default());
        let (all, on) = (Arc::clone(recipes), prepare.clone());
        // Early: a module with recipes of its own may put another result there.
        let sub =
            load.on::<event::CraftPrepare>().nested().priority(Priority::LOW).handle(move |_, ctx, e| {
                // What a crafter shows is decided when it crafts, below.
                if on.is_on()
                    && e.flags() & craft_prepare::CRAFTER == 0
                    && !all.allows(ctx, e.player(), e.recipe())?
                {
                    clear(ctx, e.player())?;
                }
                Ok(())
            })?;
        lock(&recipes.handlers).push((sub, prepare));
        let (all, on) = (Arc::clone(recipes), take.clone());
        // Late: a module that crafts by itself has cancelled the click then.
        let sub = load.on::<event::CraftItem>().priority(Priority::HIGH).ignore_cancelled().handle(
            move |_, ctx, e| {
                if on.is_on() && !all.allows(ctx, e.player(), e.recipe())? {
                    e.cancel();
                    clear(ctx, e.player())?;
                }
                Ok(())
            },
        )?;
        lock(&recipes.handlers).push((sub, take));
        let (all, on) = (Arc::clone(recipes), crafter.clone());
        let sub = load.on::<event::CrafterCraft>().ignore_cancelled().handle(move |_, ctx, e| {
            if !on.is_on() {
                return Ok(());
            }
            let Some(rule) = all.rule(e.recipe()) else {
                return Ok(());
            };
            // A crafter is nobody, so it has no permission.
            let right = rule.permission.is_none()
                && (!rule.has_plain() || {
                    let laid = ctx.world(e.world()).block_entity_at(e.pos()).contents()?;
                    rule.fits(laid.into_iter().map(Ok))?
                });
            if !right {
                e.cancel();
            }
            Ok(())
        })?;
        lock(&recipes.handlers).push((sub, crafter));
        recipes.arm();
        Ok(())
    }

    fn arm(&self) {
        let on = read(&self.rules).values().any(|r| r.permission.is_some() || r.has_plain());
        for (sub, switch) in lock(&self.handlers).iter() {
            switch.set(sub, on);
        }
    }

    fn rule(&self, recipe: &str) -> Option<Arc<Rule>> {
        read(&self.rules).get(recipe).cloned()
    }

    /// Whether a player may craft what the server found for the grid in front of them.
    fn allows(&self, ctx: &Ctx<'_>, player: Uuid, recipe: &str) -> Result<bool> {
        let Some(rule) = self.rule(recipe) else {
            return Ok(true);
        };
        if let Some(node) = &rule.permission
            && !Player::new(player).has_permission(node).unwrap_or(false)
        {
            return Ok(false);
        }
        let menu = ctx.player(player).menu();
        Ok(!rule.has_plain() || rule.fits((1..=9).map(|i| menu.slot(i)))?)
    }

    /// Lets open crafting tables compute their result again if they show one of a group, which may
    /// have changed.
    fn refresh(group: &str) {
        let own: Arc<str> = format!("{group}:").into();
        for player in Player::online().unwrap_or_default() {
            let (player, own) = (player.uuid(), Arc::clone(&own));
            // Changed recipes are there from the next tick on.
            let _ = scheduler::run_on(Owner::of_entity(player), 2, move |ctx| {
                let menu = ctx.player(player).menu();
                if custom_id(menu.slot(0)?.handle()).is_some_and(|id| id.starts_with(&*own)) {
                    menu.set_slot(1, &menu.slot(1)?)?;
                }
                Ok(())
            });
        }
    }

    /// Makes these the recipes of a group; those it had before and that are not among them go.
    /// Problems come back with the id of their recipe. Works from `enable` on, on any thread.
    pub fn replace(&self, group: &str, recipes: Vec<Recipe>, items: &CustomItems) -> Vec<(String, String)> {
        let mut problems = Vec::new();
        let mut fresh: Vec<(String, String, Ready, Recipe)> = Vec::new();
        for recipe in recipes {
            let ready = Ready::new(&recipe, items)
                .and_then(|r| Ok((r.print(&recipe.result).map_err(|e| e.to_string())?, r)));
            match ready {
                Ok((print, ready)) => fresh.push((full(group, &recipe.id), print, ready, recipe)),
                Err(problem) => problems.push((recipe.id, problem)),
            }
        }
        let prefix = full(group, "");
        let old: Vec<String> = {
            let mut known = lock(&self.known);
            let gone = |key: &String, print: &String| {
                key.starts_with(&prefix) && !fresh.iter().any(|(k, p, ..)| k == key && p == print)
            };
            let old = known.iter().filter(|(k, p)| gone(k, p)).map(|(k, _)| k.clone()).collect();
            known.retain(|k, p| !gone(k, p));
            old
        };
        let changed = !old.is_empty();
        for key in old {
            let _ = raw::recipes::remove(&key);
        }
        let mut rules: Vec<(String, Arc<Rule>)> = Vec::new();
        for (key, print, ready, recipe) in fresh {
            if !lock(&self.known).contains_key(&key) {
                // The server keeps the recipes of a plugin that was reloaded.
                let _ = raw::recipes::remove(&key);
                match ready.add(&key, &recipe.result) {
                    Ok(true) => {
                        lock(&self.known).insert(key.clone(), print);
                    }
                    Ok(false) => {
                        problems.push((recipe.id, format!("there is a recipe {key} already")));
                        continue;
                    }
                    Err(e) => {
                        problems.push((recipe.id, format!("the server refuses the recipe: {e}")));
                        continue;
                    }
                }
            }
            rules.push((key, Arc::new(ready.rule(recipe.permission))));
        }
        {
            let mut all = write(&self.rules);
            all.retain(|key, _| !key.starts_with(&prefix));
            all.extend(rules);
        }
        self.arm();
        if changed {
            Recipes::refresh(group);
        }
        problems
    }

    /// Takes every recipe back, when the plugin stops.
    pub fn clear(&self) {
        for (key, _) in std::mem::take(&mut *lock(&self.known)) {
            let _ = raw::recipes::remove(&key);
        }
        write(&self.rules).clear();
    }

    /// The full ids of a group's recipes.
    #[must_use]
    pub fn ids(&self, group: &str) -> Vec<String> {
        let prefix = full(group, "");
        lock(&self.known).keys().filter(|k| k.starts_with(&prefix)).cloned().collect()
    }

    /// Puts the recipes of a group into a player's recipe book.
    pub fn discover(&self, ctx: &Ctx<'_>, player: Uuid, group: &str) {
        for key in self.ids(group) {
            let _ = raw::recipes::discover(ctx, player, &key, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ready::symbol;
    use super::*;

    fn lines(all: &[&str]) -> Vec<String> {
        all.iter().map(|l| (*l).to_owned()).collect()
    }

    #[test]
    fn reads_shapes() {
        let Ok(Shape::Shaped(slots)) =
            Shape::parse(&lines(&["bow", "", "air", "stick", "", "", "", "", ""]), false)
        else {
            panic!("shaped");
        };
        assert_eq!(slots.len(), 9);
        assert!(!slots[0].is_empty() && slots[1].is_empty() && slots[2].is_empty() && !slots[3].is_empty());
        let Ok(Shape::Shapeless(all)) = Shape::parse(&lines(&["bow", "", "stick"]), true) else {
            panic!("shapeless");
        };
        assert_eq!(all.len(), 2);
        assert!(Shape::parse(&lines(&["", "air"]), true).is_err());
        assert!(Shape::parse(&lines(&["bow"; 8]), false).is_err());
        assert!(Shape::parse(&lines(&["bow"; 10]), false).is_err());
    }

    #[test]
    fn cuts_empty_borders() {
        let rows = |slots: [Option<usize>; 9]| {
            Ready { choices: Vec::new(), slots: slots.to_vec(), shapeless: false }.rows()
        };
        let (a, b, n) = (Some(0), Some(1), None);
        assert_eq!(rows([a, b, a, b, a, b, a, b, a]), ["ABA", "BAB", "ABA"]);
        assert_eq!(rows([n, a, n, n, b, n, n, n, n]), ["A", "B"]);
        // An empty slot in the middle stays.
        assert_eq!(rows([n, n, n, a, n, b, n, n, n]), ["A B"]);
        assert_eq!(rows([a, n, n, n, n, n, n, n, b]), ["A  ", "   ", "  B"]);
    }

    #[test]
    fn counts_custom_parts() {
        let choice = |custom| Choice { kind: choice_kind::ITEM, text: String::new(), custom };
        let ready = Ready {
            choices: vec![choice(false), choice(true)],
            slots: vec![Some(0), None, Some(1), Some(0)],
            shapeless: false,
        };
        let rule = ready.rule(None);
        assert_eq!((rule.parts, rule.custom, rule.has_plain()), (3, 1, true));
        let all = Ready { choices: vec![choice(true)], slots: vec![Some(0); 9], shapeless: false };
        assert!(!all.rule(None).has_plain());
    }

    #[test]
    fn full_ids() {
        assert_eq!(full("talismans", "archery_1"), "souleco:talismans/archery_1");
        assert_eq!(symbol(0), 'A');
        assert_eq!(symbol(8), 'I');
    }
}
