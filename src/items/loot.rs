//! Extra drops of blocks, mobs and fishing.

use std::sync::Arc;

use soulshale_plugin::abi::events::fish_state;
use soulshale_plugin::abi::game_mode;
use soulshale_plugin::prelude::*;
use soulshale_plugin::{BlockState, abi, event};

use crate::core::files::Definition;
use crate::core::lookup::ItemSpec;
use crate::core::util::{self, FastMap, FastSet, block_at, some};
use crate::core::yaml::Node;
use crate::engine::compile::Compiler;
use crate::engine::holder::Test;
use crate::engine::trigger::{Slot, Trigger, TriggerData, TriggerKind};
use crate::engine::{Engine, passes};
use crate::items::Items;
use crate::items::definition::stack_size;
use crate::module::Reload;

/// A stack that may drop.
struct Drop {
    stack: ItemStack,
    /// From 0 to 1.
    chance: f64,
    amount: Range,
}

/// One file of `loots/`.
struct Rule {
    /// From 0 to 1.
    chance: f64,
    fortune: bool,
    drops: Vec<Drop>,
    xp: Range,
    /// Empty for everywhere.
    biomes: FastSet<Key>,
    tests: Box<[Test]>,
}

/// Whole numbers from a first to a last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range(u32, u32);

impl Range {
    /// `3` or `1-3`.
    fn parse(text: &str) -> Option<Range> {
        let (from, to) = text.split_once('-').unwrap_or((text, text));
        let (from, to): (u32, u32) = (from.trim().parse().ok()?, to.trim().parse().ok()?);
        Some(Range(from.min(to).min(100_000), to.max(from).min(100_000)))
    }

    fn roll(self) -> u32 {
        self.0 + u32::try_from(util::random_index((self.1 - self.0) as usize + 1)).unwrap_or(0)
    }
}

/// The loaded loot by what it drops from.
#[derive(Default)]
pub struct Loot {
    blocks: FastMap<Key, Vec<Arc<Rule>>>,
    mobs: FastMap<Key, Vec<Arc<Rule>>>,
    fishing: Vec<Arc<Rule>>,
    /// How many files there are.
    pub count: usize,
}

impl Loot {
    /// Compiles the files.
    pub fn load(r: &mut Reload<'_, '_>, definitions: &[Definition]) -> Loot {
        let mut loot = Loot::default();
        for def in definitions {
            let (at, node) = (def.path.as_str(), &def.node);
            let compiler = &mut *r.compiler;
            let kind = node.str_or("type", "block").to_ascii_lowercase();
            let registry = match kind.as_str() {
                "block" => "minecraft:block",
                "mob" => "minecraft:entity_type",
                "fishing" => "",
                other => {
                    compiler
                        .note(at, format_args!("`type` is block, mob or fishing, not `{other}`; skipped"));
                    continue;
                }
            };
            let Some(rule) = rule(compiler, at, node).map(Arc::new) else {
                continue;
            };
            loot.count += 1;
            if registry.is_empty() {
                loot.fishing.push(rule);
                continue;
            }
            let targets = compiler.keys(at, registry, node.get("targets"));
            if targets.is_empty() {
                compiler.note(at, "`targets` names nothing, so it never drops");
            }
            let index = if kind == "mob" { &mut loot.mobs } else { &mut loot.blocks };
            for target in targets {
                index.entry(target).or_default().push(Arc::clone(&rule));
            }
        }
        loot
    }

    /// Whether blocks, mobs and fishing have loot.
    #[must_use]
    pub fn uses(&self) -> [bool; 3] {
        [!self.blocks.is_empty(), !self.mobs.is_empty(), !self.fishing.is_empty()]
    }
}

fn rule(compiler: &mut Compiler<'_>, at: &str, node: &Node) -> Option<Rule> {
    let range = |compiler: &mut Compiler<'_>, node: &Node, default: u32| {
        let Some(text) = node.text() else {
            return Range(default, default);
        };
        Range::parse(&text).unwrap_or_else(|| {
            compiler.note(at, format_args!("`{text}` is no whole number or range (1-3)"));
            Range(default, default)
        })
    };
    let mut drops = Vec::new();
    for item in node.get("items").list() {
        let text = item.str_or("item", "");
        let stack = ItemSpec::parse(&text).ok().and_then(|s| s.build(&compiler.engine.items));
        let Some(stack) = stack.filter(|s| !s.is_empty()) else {
            compiler.note(at, format_args!("the item `{text}` does not exist"));
            continue;
        };
        let given = stack.count().unwrap_or(1).max(1);
        let amount = range(compiler, item.get("amount"), given);
        drops.push(Drop { stack, chance: item.f64_or("chance", 1.0), amount });
    }
    let xp = range(compiler, node.get("xp"), 0);
    if drops.is_empty() && xp.1 == 0 {
        compiler.note(at, "it has neither items nor xp; skipped");
        return None;
    }
    // Worlds are a condition like the others.
    let mut conditions = Vec::new();
    if !node.get("worlds").strings().is_empty() {
        let args = Node::Map(vec![("worlds".into(), node.get("worlds").clone())]);
        conditions.push(Node::Map(vec![("id".into(), Node::Str("in_world".into())), ("args".into(), args)]));
    }
    conditions.extend(node.get("conditions").list().iter().cloned());
    let biomes = node.get("biomes");
    let wanted = compiler.keys(at, "minecraft:worldgen/biome", biomes);
    if wanted.is_empty() && !biomes.strings().is_empty() {
        return None;
    }
    Some(Rule {
        chance: node.f64_or("chance", 1.0),
        fortune: node.bool_or("fortune", false),
        drops,
        xp,
        biomes: wanted,
        tests: compiler.conditions(at, &Node::List(conditions)),
    })
}

/// Where and for whom loot is rolled.
struct Place<'a> {
    engine: &'a Arc<Engine>,
    ctx: &'a Ctx<'a>,
    world: WorldHandle,
    player: Uuid,
    pos: BlockPos,
    /// The level of fortune on the tool.
    fortune: u32,
}

impl Place<'_> {
    fn holds(&self, rule: &Rule, kind: TriggerKind) -> bool {
        if util::random() >= rule.chance {
            return false;
        }
        if !rule.biomes.is_empty()
            && !self.ctx.world(self.world).biome(self.pos).is_ok_and(|b| rule.biomes.contains(&b))
        {
            return false;
        }
        rule.tests.is_empty() || {
            let data = TriggerData::new(kind, self.world, self.player);
            passes(&rule.tests, &Trigger::new(self.engine, self.ctx, data))
        }
    }

    /// Rolls what drops of a rule.
    fn roll(&self, rule: &Rule, out: &mut Vec<ItemStack>) -> Result<()> {
        for drop in rule.drops.iter().filter(|d| util::random() < d.chance) {
            let mut amount = drop.amount.roll();
            if rule.fortune && self.fortune > 0 {
                amount = amount.saturating_mul(Range(1, self.fortune + 1).roll());
            }
            if amount == 0 {
                continue;
            }
            let stack = drop.stack.try_clone()?;
            stack.set_count(amount.min(stack_size(&stack)))?;
            out.push(stack);
        }
        Ok(())
    }
}

/// Whether drops are none of this player's business.
fn is_builder(player: Uuid) -> bool {
    Player::new(player)
        .info()
        .is_ok_and(|i| matches!(i.game_mode, game_mode::CREATIVE | game_mode::SPECTATOR))
}

fn copies(list: &[soulshale_plugin::event::ItemRef<'_>]) -> Result<Vec<ItemStack>> {
    list.iter().map(|i| i.to_owned()).collect()
}

fn handles(list: &[ItemStack]) -> Vec<abi::ItemStack> {
    list.iter().map(ItemStack::handle).collect()
}

fn experience(rules: &[&Arc<Rule>]) -> i32 {
    i32::try_from(rules.iter().map(|r| r.xp.roll()).sum::<u32>()).unwrap_or(0)
}

impl Items {
    /// A block drops its items.
    pub(super) fn block_loot(&self, ctx: &Ctx<'_>, e: &mut event::BlockDropEvent<'_>) -> Result<()> {
        let loaded = self.loaded();
        let Some(rules) = loaded.loot.blocks.get(&BlockState(e.state()).kind()?) else {
            return Ok(());
        };
        let Some(player) = some(e.player()).filter(|p| !is_builder(*p)) else {
            return Ok(());
        };
        let fortune = if rules.iter().any(|r| r.fortune) { fortune(ctx, player)? } else { 0 };
        let place = Place { engine: &self.engine, ctx, world: e.world(), player, pos: e.pos(), fortune };
        let hit: Vec<_> = rules.iter().filter(|r| place.holds(r, TriggerKind::BlockItemDrop)).collect();
        if hit.is_empty() {
            return Ok(());
        }
        let mut drops = copies(&e.drops())?;
        let before = drops.len();
        for rule in &hit {
            place.roll(rule, &mut drops)?;
        }
        if drops.len() > before {
            e.set_drops(&handles(&drops));
        }
        e.set_experience(e.experience().saturating_add(experience(&hit)));
        Ok(())
    }

    /// A mob a player killed drops its items.
    pub(super) fn mob_loot(&self, ctx: &Ctx<'_>, e: &mut event::EntityDropsEvent<'_>) -> Result<()> {
        let loaded = self.loaded();
        let Some(rules) = loaded.loot.mobs.get(&Key::from_raw(e.kind())) else {
            return Ok(());
        };
        let Some(player) = some(e.killer()).filter(|k| !util::is(*k, e.entity()) && !is_builder(*k)) else {
            return Ok(());
        };
        let pos = block_at(ctx.entity(e.entity()).location()?.pos);
        let place = Place { engine: &self.engine, ctx, world: e.world(), player, pos, fortune: 0 };
        let hit: Vec<_> = rules.iter().filter(|r| place.holds(r, TriggerKind::EntityItemDrop)).collect();
        if hit.is_empty() {
            return Ok(());
        }
        let mut drops = copies(&e.drops())?;
        let before = drops.len();
        for rule in &hit {
            place.roll(rule, &mut drops)?;
        }
        if drops.len() > before {
            e.set_drops(&handles(&drops));
        }
        e.set_experience(e.experience().saturating_add(experience(&hit)));
        Ok(())
    }

    /// A player reels something in: the first item rolled takes the place of the catch.
    pub(super) fn fish_loot(&self, ctx: &Ctx<'_>, e: &mut event::FishEvent<'_>) -> Result<()> {
        let player = e.player();
        let Some(caught) = some(e.caught()).filter(|_| e.state() == fish_state::CAUGHT_FISH) else {
            return Ok(());
        };
        if is_builder(player) {
            return Ok(());
        }
        let loaded = self.loaded();
        let at = ctx.entity(player).location()?;
        let place =
            Place { engine: &self.engine, ctx, world: at.world, player, pos: block_at(at.pos), fortune: 0 };
        let mut drops = Vec::new();
        let mut xp = 0;
        for rule in loaded.loot.fishing.iter().filter(|r| place.holds(r, TriggerKind::CatchFish)) {
            place.roll(rule, &mut drops)?;
            xp += experience(&[rule]);
        }
        e.set_experience(e.experience().saturating_add(xp));
        let Some(stack) = drops.first() else {
            return Ok(());
        };
        // The catch joins the world only after the event.
        let nbt = format!("{{Item:{}}}", stack.to_snbt()?);
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| ctx.entity(caught).merge_nbt(&nbt))
            .map(|_| ())
    }
}

/// The level of fortune on the tool in the hand.
fn fortune(ctx: &Ctx<'_>, player: Uuid) -> Result<u32> {
    let Some(tool) = crate::core::inv::special_at(ctx, player, Slot::MainHand)? else {
        return Ok(0);
    };
    let enchantments = tool.component("minecraft:enchantments").unwrap_or_default();
    let level = crate::core::snbt::numbers(&enchantments).into_iter().find(|(n, _)| n == "minecraft:fortune");
    Ok(level.and_then(|(_, l)| u32::try_from(l).ok()).unwrap_or(0).min(255))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(Range::parse("3"), Some(Range(3, 3)));
        assert_eq!(Range::parse("1 - 3"), Some(Range(1, 3)));
        assert_eq!(Range::parse("5-2"), Some(Range(2, 5)));
        assert_eq!((Range::parse("x"), Range::parse("-1")), (None, None));
        for _ in 0..100 {
            assert!((2..=5).contains(&Range(2, 5).roll()));
        }
        assert_eq!(Range(4, 4).roll(), 4);
    }
}
