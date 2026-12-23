//! Compiles `effects:` and `conditions:` sections into [`Holder`]s.
//!
//! Compiling happens at start and on `/souleco reload` only. Every problem becomes a note with
//! the file and the place, and the broken entry is left out, so one typo never stops the rest.

use std::sync::Arc;

use soulshale_plugin::Key;

use crate::core::expr::Num;
use crate::core::lookup::ItemTest;
use crate::core::util::{FastSet, namespaced};
use crate::core::yaml::{Node, same_key};
use crate::engine::attributes::Attribute;
use crate::engine::holder::{
    AttributeEntry, AuraEntry, Block, Body, Check, Effect, Holder, Mutator, Passive, PassiveEntry, Test,
};
use crate::engine::trigger::{Trigger, TriggerKind, TriggerMask};
use crate::engine::{Engine, conditions, filters};

mod args;

pub use args::Args;

mod checks;

/// What an effect id compiles to.
pub enum Built {
    /// Runs on triggers.
    Run(Box<dyn Effect>),
    /// Runs on triggers; on these if the configuration names none.
    Triggered(TriggerMask, Box<dyn Effect>),
    /// Changes a number permanently.
    Passive(Passive, u32, Num),
    /// Changes several numbers permanently.
    Passives(Vec<(Passive, u32, Num)>),
    /// Changes an attribute permanently.
    Attribute(Attribute, Num),
    /// Gives a holder to players around permanently.
    Aura(Num, Arc<Holder>),
}

/// Makes an effect from its arguments; `None` after noting what is wrong.
pub type BuildEffect = Arc<dyn Fn(&mut Args<'_, '_>) -> Option<Built> + Send + Sync>;

/// Makes a condition from its arguments; `None` after noting what is wrong.
pub type BuildCondition = Arc<dyn Fn(&mut Args<'_, '_>) -> Option<Box<dyn Check>> + Send + Sync>;

/// The compiler of one configuration run.
pub struct Compiler<'e> {
    /// The engine, for its effects and custom items.
    pub engine: &'e Engine,
    /// Every problem found.
    pub notes: Vec<String>,
    depth: usize,
}

/// Effects nested deeper than this are refused.
const MAX_DEPTH: usize = 8;

/// A condition or filter that could not be compiled. Leaving it out instead would let an effect
/// run for players or blocks it is not meant for.
struct Never;

impl Check for Never {
    fn holds(&self, _t: &Trigger<'_>) -> bool {
        false
    }
    fn cost(&self) -> u8 {
        0
    }
}

/// The effects and conditions that a module registers. While it is switched off they do nothing,
/// and that is no mistake of the configuration that uses them.
const MODULE_EFFECTS: &[(&str, &[&str])] = &[
    (
        "skills",
        &[
            "add_stat",
            "add_stat_temporarily",
            "multiply_stat",
            "multiply_stat_temporarily",
            "multiply_all_stats",
            "skill_xp_multiplier",
            "give_skill_xp",
            "give_skill_xp_naturally",
            "make_skill_crit",
            "give_magic",
            "multiply_magic",
            "magic_regen_multiplier",
            "has_skill_level",
            "stat_above",
            "stat_below",
            "stat_equals",
            "above_magic",
            "below_magic",
        ],
    ),
    ("enchants", &["apply_random_enchant", "remove_this_enchant"]),
    ("items", &["raise_mining_tier"]),
];

/// The module an effect or condition belongs to; `None` for those of the engine.
#[must_use]
pub fn module_of(effect: &str) -> Option<&'static str> {
    MODULE_EFFECTS.iter().find(|(_, all)| all.contains(&effect)).map(|(module, _)| *module)
}

/// The arguments every effect takes besides its own.
const COMMON: [&str; 8] =
    ["chance", "cooldown", "send_cooldown_message", "delay", "every", "require", "effects", "chain_mode"];

impl<'e> Compiler<'e> {
    /// A compiler without notes.
    #[must_use]
    pub fn new(engine: &'e Engine) -> Compiler<'e> {
        Compiler { engine, notes: Vec::new(), depth: 0 }
    }

    /// Notes a problem at a place.
    pub fn note(&mut self, at: &str, problem: impl std::fmt::Display) {
        self.notes.push(format!("{at}: {problem}"));
    }

    /// Compiles the `effects` and `conditions` of a definition.
    pub fn holder(&mut self, id: &str, at: &str, node: &Node) -> Arc<Holder> {
        self.holder_of(id, at, node.get("effects"), node.get("conditions"))
    }

    /// Compiles a list of effects with conditions.
    pub fn holder_of(&mut self, id: &str, at: &str, effects: &Node, conditions: &Node) -> Arc<Holder> {
        let mut parts = Parts::default();
        for (i, entry) in effects.list().iter().enumerate() {
            self.entry(&format!("{at}, effect {}", i + 1), entry, &mut parts);
        }
        Arc::new(Holder {
            uid: Holder::next_uid(),
            id: id.into(),
            blocks: parts.blocks.into(),
            passives: parts.passives.into(),
            attributes: parts.attributes.into(),
            auras: parts.auras.into(),
            conditions: self.conditions(at, conditions),
        })
    }

    fn entry(&mut self, at: &str, node: &Node, parts: &mut Parts) {
        if node.has("effects") && !node.has("id") {
            parts.blocks.extend(self.block(at, node, true));
            return;
        }
        let Some(id) = node.get("id").text() else {
            self.note(at, "an `id` is missing");
            return;
        };
        let at = format!("{at} ({id})");
        let Some(built) = self.build(&at, &id, node) else {
            return;
        };
        let passive = |c: &mut Self| c.conditions(&at, node.get("conditions"));
        match built {
            Built::Run(effect) => {
                parts.blocks.extend(self.gates(&at, node, Body::One(effect), true, 0));
            }
            Built::Triggered(default, effect) => {
                parts.blocks.extend(self.gates(&at, node, Body::One(effect), true, default));
            }
            Built::Passive(kind, param, value) => {
                let conditions = passive(self);
                parts.passives.push(PassiveEntry { kind, param, value, conditions });
            }
            Built::Passives(all) => {
                for (kind, param, value) in all {
                    let conditions = passive(self);
                    parts.passives.push(PassiveEntry { kind, param, value, conditions });
                }
            }
            Built::Attribute(attribute, value) => {
                let conditions = passive(self);
                parts.attributes.push(AttributeEntry { attribute, value, conditions });
            }
            Built::Aura(radius, holder) => {
                let conditions = passive(self);
                parts.auras.push(AuraEntry { radius, holder, conditions });
            }
        }
    }

    /// Notes the arguments nothing reads.
    fn unused(&mut self, at: &str, args: &Node, used: &[&str]) {
        for (key, _) in args.map() {
            if !used.iter().any(|k| same_key(k, key)) {
                self.note(at, format_args!("the argument `{key}` is not used"));
            }
        }
    }

    fn build(&mut self, at: &str, id: &str, node: &Node) -> Option<Built> {
        let id = id.trim().to_ascii_lowercase().replace('-', "_");
        let Some(build) = self.engine.effect(&id) else {
            if !self.engine.is_switched_off(&id) {
                self.note(at, "there is no such effect");
            }
            return None;
        };
        let mut args = Args { compiler: self, node: node.get("args"), at, used: Vec::new() };
        let built = build(&mut args);
        let used = std::mem::take(&mut args.used);
        if built.is_some() {
            let costs = |key: &str| self.engine.has_purse() && currency(key).is_some();
            let known: Vec<&str> =
                node.get("args").map().iter().map(|(k, _)| k.as_ref()).filter(|k| costs(k)).collect();
            self.unused(at, node.get("args"), &[&COMMON[..], &used, &known].concat());
        }
        built
    }

    /// Compiles one entry that must run on a trigger, or inside a chain.
    fn block(&mut self, at: &str, node: &Node, top: bool) -> Option<Block> {
        if self.depth >= MAX_DEPTH {
            self.note(at, "the effects are nested too deeply");
            return None;
        }
        self.depth += 1;
        let block = self.block_inner(at, node, top);
        self.depth -= 1;
        block
    }

    fn block_inner(&mut self, at: &str, node: &Node, top: bool) -> Option<Block> {
        let chain = if node.has("effects") { node.get("effects") } else { node.get("args.effects") };
        if !node.has("id") {
            let blocks = self.chain(at, chain);
            if blocks.is_empty() {
                self.note(at, "the chain has no effects");
                return None;
            }
            let mode = node.str_or("args.chain-mode", "normal").to_ascii_lowercase();
            if mode != "normal" && mode != "random" {
                self.note(at, format_args!("there is no chain mode `{mode}` (normal, random)"));
            }
            let random = mode == "random";
            let body = if random { Body::Random(blocks.into()) } else { Body::Chain(blocks.into()) };
            return self.gates(at, node, body, top, 0);
        }
        let id = node.str_or("id", "");
        let at = format!("{at} ({id})");
        match self.build(&at, &id, node)? {
            Built::Run(effect) => self.gates(&at, node, Body::One(effect), top, 0),
            Built::Triggered(default, effect) => self.gates(&at, node, Body::One(effect), top, default),
            _ => {
                self.note(&at, "a permanent effect cannot run on a trigger or in a chain");
                None
            }
        }
    }

    /// Compiles a list of effects that run one after the other, for chains and effects that take
    /// effects as an argument.
    pub fn chain(&mut self, at: &str, effects: &Node) -> Vec<Block> {
        effects
            .list()
            .iter()
            .enumerate()
            .filter_map(|(i, n)| self.block(&format!("{at}, effect {}", i + 1), n, false))
            .collect()
    }

    fn gates(&mut self, at: &str, node: &Node, body: Body, top: bool, default: TriggerMask) -> Option<Block> {
        let mut triggers = 0;
        let mut period = 0;
        let names = if node.has("triggers") { node.get("triggers") } else { node.get("trigger") };
        for name in names.strings() {
            match TriggerKind::named(&name) {
                Some(TriggerKind::Static) => {
                    let ticks = name.rsplit(['_', '-']).next().and_then(|n| n.parse::<u32>().ok());
                    match ticks.filter(|n| *n > 0) {
                        Some(n) => {
                            period = n;
                            triggers |= TriggerKind::Static.bit();
                        }
                        None => self.note(at, format_args!("`{name}` needs a number of ticks")),
                    }
                }
                Some(kind) => triggers |= kind.bit(),
                None => self.note(at, format_args!("there is no trigger `{name}`")),
            }
        }
        if triggers == 0 {
            triggers = default;
        }
        if top && triggers == 0 {
            self.note(at, "a trigger is missing");
            return None;
        }
        let args = node.get("args");
        if !top && (args.has("cooldown") || self.depth > 1 && args.has("every")) {
            self.note(at, "`cooldown` and `every` work only on the chain itself");
        }
        let filters_node = if node.has("filters") { node.get("filters") } else { node.get("filter") };
        let mut mutators = Vec::new();
        for m in node.get("mutators").list() {
            let id = m.str_or("id", "").replace('-', "_");
            match mutator(&id) {
                Some(m) => mutators.push(m),
                None => self.note(at, format_args!("there is no mutator `{id}`")),
            }
        }
        let conditions = if args.has("conditions") && !node.has("conditions") {
            // Effects that take conditions as an argument read them there themselves.
            Vec::new().into()
        } else {
            self.conditions(at, node.get("conditions"))
        };
        Some(Block {
            triggers,
            period,
            filters: self.filters(at, filters_node),
            conditions,
            mutators: mutators.into(),
            chance: self.num(at, args.get("chance"), 100.0),
            cooldown: self.num(at, args.get("cooldown"), 0.0),
            cooldown_message: args.bool_or("send_cooldown_message", true),
            delay: self.num(at, args.get("delay"), 0.0),
            every: u32::try_from(args.i64_or("every", 1)).unwrap_or(1).max(1),
            require: args.has("require").then(|| self.num(at, args.get("require"), 1.0)),
            costs: self.costs(at, args),
            body: Arc::new(body),
        })
    }

    /// The `<currency>_cost` arguments, if a module keeps currencies.
    fn costs(&mut self, at: &str, args: &Node) -> Box<[(u32, Num)]> {
        if !self.engine.has_purse() {
            return Box::default();
        }
        let named = args.map().iter().filter_map(|(key, value)| Some((currency(key)?, value)));
        named.map(|(name, value)| (self.engine.intern(&name), self.num(at, value, 0.0))).collect()
    }
}

#[derive(Default)]
struct Parts {
    blocks: Vec<Block>,
    passives: Vec<PassiveEntry>,
    attributes: Vec<AttributeEntry>,
    auras: Vec<AuraEntry>,
}

/// The currency of a `<currency>_cost` argument.
fn currency(key: &str) -> Option<String> {
    let name = key.strip_suffix("_cost").or(key.strip_suffix("-cost"))?;
    (!name.is_empty()).then(|| name.to_ascii_lowercase().replace('-', "_"))
}

fn mutator(id: &str) -> Option<Mutator> {
    Some(match id {
        "victim_as_player" => Mutator::VictimAsPlayer,
        "target_self" => Mutator::PlayerAsVictim,
        "switch_roles" => Mutator::SwapPlayerAndVictim,
        "location_to_victim" => Mutator::LocationToVictim,
        "happens_at_player" => Mutator::LocationToPlayer,
        "happens_at_block" => Mutator::LocationToBlock,
        "happens_at_projectile" => Mutator::LocationToProjectile,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_know_their_module() {
        assert_eq!(module_of("add_stat"), Some("skills"));
        assert_eq!(module_of("damage_multiplier"), None);
        assert_eq!(module_of("raise_mining_tier"), Some("items"));
        assert_eq!(module_of("no_such_effect"), None);
    }
}
