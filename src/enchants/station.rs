//! The rules at the enchanting table and the anvil that a data pack cannot express: permissions,
//! limits, requirements, items the table refuses, and what an anvil costs.
//!
//! The events only come while somebody uses such a block; handlers nothing is configured for rest.

use std::sync::Arc;

use soulshale_plugin::abi;
use soulshale_plugin::event::{AnvilPrepareEvent, EnchantEvent};
use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, Load, Subscription};

use crate::core::lookup::{lent, tag_keys};
use crate::core::rest::Switch;
use crate::core::text;
use crate::core::util::{self, FastSet, lock};
use crate::core::yaml::Node;
use crate::enchants::defs::Book;
use crate::enchants::{Enchants, Live, item};
use crate::engine::trigger::{TriggerData, TriggerKind};
use crate::plugin::SoulEco;

/// From this cost on the client writes "Too Expensive!", whatever the server says.
const TOO_EXPENSIVE: i32 = 40;
/// How enchantable an item is that the game does not let onto the table; that of diamond.
const ENCHANTABLE: &str = "{value:10}";

/// What a handler is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Duty {
    /// Checks what the table gives.
    Table,
    /// Lets more items onto the table.
    Extra,
    /// Checks and prices what the anvil makes.
    Anvil,
    /// Lifts the anvil's own limit.
    AnvilOpened,
}

/// A registered handler.
#[derive(Clone)]
pub struct Handler(Subscription, Duty, Switch);

/// The settings behind the handlers.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    /// Whether the table gives any of ours.
    table: bool,
    /// The most enchantments the table gives at once.
    cap: usize,
    /// Items the table takes although the game says no.
    extra: FastSet<Key>,
    /// The most enchantments on an item from the anvil.
    limit: Option<usize>,
    /// The cost to the power of this.
    exponent: f64,
    /// The cost from which there is no result; `None` for no limit.
    max_cost: Option<i32>,
    /// Whether a higher cost becomes the highest one instead.
    clamp: bool,
    /// Whether each use of an anvil makes the next one dearer.
    rework: bool,
    /// Whether names may have colour codes, with the permission.
    colors: bool,
    /// Whether any enchantment needs a look at what the anvil makes.
    strict: bool,
}

impl Rules {
    /// Reads `config.yml` and the items of `targets.yml`.
    pub fn read(config: &Node, targets: &Node, book: &Book, notes: &mut Vec<String>) -> Rules {
        let table = book.sources.table && book.own().any(|e| e.enchantable);
        let mut extra = FastSet::default();
        if table {
            for name in targets.get("extra-enchantable-items").strings() {
                let id = name.trim().trim_start_matches('*').to_ascii_lowercase();
                let found = match id.strip_prefix('#') {
                    Some(tag) => tag_keys("minecraft:item", tag.strip_prefix("items_").unwrap_or(tag)),
                    None => Key::of(&util::namespaced(&id)).map(|k| vec![k]).map_err(|e| e.to_string()),
                };
                match found {
                    Ok(keys) => extra.extend(keys),
                    Err(e) => {
                        notes.push(format!("enchants/targets.yml, extra-enchantable-items, `{name}`: {e}"))
                    }
                }
            }
        }
        let positive =
            |path: &str, default: i64| usize::try_from(config.i64_or(path, default)).ok().filter(|n| *n > 0);
        let strict =
            book.own().any(|e| e.no_anvil || !e.required.is_empty() || e.kind.limit.is_some_and(|l| l > 1));
        Rules {
            table,
            cap: positive("enchanting-table.cap", 5).unwrap_or(usize::MAX),
            extra,
            limit: positive("anvil.enchant-limit", -1),
            exponent: config.f64_or("anvil.cost-exponent", 0.95).clamp(0.1, 3.0),
            max_cost: positive("anvil.max-repair-cost", 40).and_then(|n| i32::try_from(n).ok()),
            clamp: config.bool_or("anvil.clamp-repair-cost", true),
            rework: config.bool_or("anvil.use-rework-penalty", true),
            colors: config.bool_or("anvil.color-names", true),
            strict,
        }
    }

    /// Whether we price the anvil: its own limit must not get in the way then.
    fn prices(&self) -> bool {
        self.clamp || self.max_cost != Some(TOO_EXPENSIVE) || (self.exponent - 1.0).abs() > 1e-9
    }

    fn needs(&self, duty: Duty) -> bool {
        match duty {
            Duty::Table => self.table,
            Duty::Extra => !self.extra.is_empty(),
            Duty::Anvil => {
                self.strict || self.limit.is_some() || self.prices() || !self.rework || self.colors
            }
            Duty::AnvilOpened => self.prices(),
        }
    }

    /// The cost shown for a cost of the game; `None` for no result.
    fn price(&self, cost: i32, creative: bool) -> Option<i32> {
        #[allow(clippy::cast_possible_truncation, reason = "clamped")]
        let cost = f64::from(cost.max(0)).powf(self.exponent).round().clamp(0.0, 32_000.0) as i32;
        match self.max_cost {
            Some(max) if cost >= max && self.clamp => Some((max - 1).max(1)),
            Some(max) if cost >= max && !creative => None,
            _ => Some(cost),
        }
    }
}

/// Switches the handlers for new rules.
pub fn arm(handlers: &[Handler], rules: &Rules) {
    for Handler(sub, duty, switch) in handlers {
        switch.set(sub, rules.needs(*duty));
    }
}

/// Registers the handlers, all at rest until the first reload.
pub fn register(load: &mut Load<SoulEco, Concurrent>, enchants: &Arc<Enchants>) -> Result<()> {
    let add = |sub: Subscription, duty, switch| lock(&enchants.handlers).push(Handler(sub, duty, switch));
    let e = Arc::clone(enchants);
    let switch = Switch::default();
    let on = switch.clone();
    let sub = load.on::<event::EnchantItem>().ignore_cancelled().handle(move |_, ctx, event| {
        if !on.is_on() {
            return Ok(());
        }
        e.check_table(ctx, event);
        Ok(())
    })?;
    add(sub, Duty::Table, switch);
    let e = Arc::clone(enchants);
    let switch = Switch::default();
    let on = switch.clone();
    let sub = load.on::<event::InventoryClick>().ignore_cancelled().handle(move |_, _, event| {
        if !on.is_on() {
            return Ok(());
        }
        if event.menu_type() == "minecraft:enchantment" { e.on_table(event.player()) } else { Ok(()) }
    })?;
    add(sub, Duty::Extra, switch);
    let e = Arc::clone(enchants);
    let switch = Switch::default();
    let on = switch.clone();
    let sub = load.on::<event::InventoryDrag>().ignore_cancelled().handle(move |_, _, event| {
        if !on.is_on() {
            return Ok(());
        }
        if event.menu_type() == "minecraft:enchantment" { e.on_table(event.player()) } else { Ok(()) }
    })?;
    add(sub, Duty::Extra, switch);
    let e = Arc::clone(enchants);
    let switch = Switch::default();
    let on = switch.clone();
    let sub = load.on::<event::AnvilPrepare>().nested().handle(move |_, ctx, event| {
        if !on.is_on() {
            return Ok(());
        }
        if let Err(error) = e.check_anvil(ctx, event) {
            util::failed("the anvil", &error);
        }
        Ok(())
    })?;
    add(sub, Duty::Anvil, switch);
    let switch = Switch::default();
    let on = switch.clone();
    let sub = load.on::<event::InventoryOpen>().nested().ignore_cancelled().handle(move |_, _, event| {
        if !on.is_on() {
            return Ok(());
        }
        if event.menu_type() == "minecraft:anvil" {
            let player = event.player();
            // The menu is there once the event is over; it is still empty then.
            scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                let menu = ctx.player(player).menu();
                let mut state = menu.anvil()?;
                state.maximum_repair_cost = i32::MAX;
                menu.set_anvil(&state)
            })?;
        }
        Ok(())
    })?;
    add(sub, Duty::AnvilOpened, switch);
    arm(&lock(&enchants.handlers), &Rules::default());
    Ok(())
}

impl Enchants {
    /// Lets the table take an item the game does not: once it lies there, it gets the component
    /// that decides it.
    fn on_table(self: &Arc<Self>, player: Uuid) -> Result<()> {
        let live = self.live();
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            let stack = ctx.player(player).menu_slot(0)?;
            if stack.is_empty()
                || !live.rules.extra.contains(&stack.kind()?)
                || stack.component("minecraft:enchantable").is_ok_and(|c| !c.is_empty())
                || item::working(&stack).is_some()
            {
                return Ok(());
            }
            stack.set_component("minecraft:enchantable", ENCHANTABLE)?;
            ctx.player(player).set_menu_slot(0, &stack)
        })
        .map(|_| ())
    }

    /// Takes away what the player may not get from the table, and tells the engine about a
    /// special one.
    fn check_table(self: &Arc<Self>, ctx: &Ctx<'_>, event: &mut EnchantEvent<'_>) {
        let player = event.player();
        let live = self.live();
        let (mut kept, mut gone): (Vec<&str>, Vec<String>) = (Vec::new(), Vec::new());
        for (key, _) in item::levels(event.enchantments()) {
            let own = live.book.get(key).filter(|e| e.own);
            let allowed = own.is_none_or(|e| {
                let same = |k: &&&str| live.book.get(k).is_some_and(|o| o.kind.id == e.kind.id);
                e.kind.limit.is_none_or(|limit| kept.iter().filter(same).count() < limit)
                    && Player::new(player)
                        .has_permission(&format!("ecoenchants.fromtable.{}", e.id))
                        .unwrap_or(true)
            });
            if allowed && kept.len() < live.rules.cap {
                kept.push(key);
            } else {
                gone.push(key.to_owned());
            }
        }
        if kept.is_empty() && !gone.is_empty() {
            event.cancel();
            self.lang.send(player, "nothing-allowed", &[]);
            return;
        }
        let special = kept.iter().any(|k| live.book.get(k).is_some_and(|e| e.kind.id == "special"))
            && self.engine.wants(player, TriggerKind::EnchantSpecial.bit()).is_some();
        if gone.is_empty() && !special {
            return;
        }
        let world = ctx.entity(player).location().map(|l| l.world);
        let engine = Arc::clone(&self.engine);
        // The item has its enchantments once the event is over.
        let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            if !gone.is_empty() {
                let stack = ctx.player(player).menu_slot(0)?;
                let mut list = item::read(&stack);
                list.retain(|(key, _)| !gone.contains(key));
                item::write(&stack, &list)?;
                ctx.player(player).set_menu_slot(0, &stack)?;
            }
            if special {
                engine.fire(ctx, TriggerData::new(TriggerKind::EnchantSpecial, world?, player));
            }
            Ok(())
        });
    }

    /// Checks and prices the result of an anvil.
    fn check_anvil(&self, ctx: &Ctx<'_>, event: &mut AnvilPrepareEvent<'_>) -> Result<()> {
        let handle = event.result().handle();
        if handle == abi::item_stack::EMPTY {
            return Ok(());
        }
        let result = lent(handle);
        if result.is_empty() {
            return Ok(());
        }
        let live = self.live();
        let rules = &live.rules;
        let player = ctx.player(event.player());
        if rules.strict || rules.limit.is_some() {
            let (left, right) = (player.menu_slot(0)?, player.menu_slot(1)?);
            let (before, added) = (item::read(&left), item::read(&right));
            let locked = |list: &[(String, u32)]| {
                list.iter().any(|(k, _)| live.book.get(k).is_some_and(|e| e.no_anvil))
            };
            let made = item::read(&result);
            let list = checked(&live, &before, &made, item::is_book(&left));
            let nothing_new = list == before && !added.is_empty() && item::is_book(&right);
            if locked(&before) || locked(&added) || nothing_new {
                event.set_cost(0);
                return result.set_count(0);
            }
            if list != made {
                item::write(&result, &list)?;
            }
        }
        if !rules.rework {
            result.set_component("minecraft:repair_cost", "0")?;
        }
        if rules.prices() && event.cost() > 0 {
            let creative = player.game_mode()? == i64::from(abi::game_mode::CREATIVE);
            match rules.price(event.cost(), creative) {
                Some(cost) => event.set_cost(cost.max(1)),
                None => {
                    event.set_cost(0);
                    return result.set_count(0);
                }
            }
        }
        let name = event.name();
        if rules.colors
            && name.contains('&')
            && Player::new(event.player()).has_permission("ecoenchants.anvil.color")?
        {
            // Only codes like `&a`: tags could do more than colour.
            let name = name.replace(['<', '>', '%'], "");
            result.apply(&ItemMeta::new().name(text::item(&name)))?;
        }
        Ok(())
    }
}

/// The enchantments an anvil may make of `before`: without new ones that lack what they require
/// or are too many, and without those that make way for a new one. A book takes everything that
/// goes together.
fn checked(live: &Live, before: &[(String, u32)], made: &[(String, u32)], book: bool) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = made.to_vec();
    out.retain(|(k, _)| before.iter().any(|(b, _)| b == k));
    for (key, level) in made {
        if before.iter().any(|(b, _)| b == key) {
            continue;
        }
        if live.rules.limit.is_some_and(|limit| out.len() >= limit) {
            break;
        }
        let Some(e) = live.book.get(key).filter(|e| e.own && !book) else {
            out.push((key.clone(), *level));
            continue;
        };
        let met = e.required.iter().all(|r| before.iter().any(|(k, l)| *k == r.key && *l >= r.level));
        let same = out.iter().filter(|(k, _)| live.book.get(k).is_some_and(|o| o.kind.id == e.kind.id));
        if met && e.kind.limit.is_none_or(|limit| same.count() < limit) {
            out.retain(|(k, _)| !e.required.iter().any(|r| r.remove && r.key == *k));
            out.push((key.clone(), *level));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enchants::defs::tests::defaults;

    fn rules() -> Rules {
        Rules { exponent: 1.0, max_cost: Some(TOO_EXPENSIVE), rework: true, cap: 5, ..Rules::default() }
    }

    #[test]
    fn prices() {
        let r = rules();
        assert!(!r.prices() && !r.needs(Duty::Anvil) && !r.needs(Duty::AnvilOpened));
        assert_eq!((r.price(39, false), r.price(40, false), r.price(60, true)), (Some(39), None, Some(60)));
        let r = Rules { clamp: true, exponent: 0.95, ..rules() };
        assert!(r.needs(Duty::Anvil) && r.needs(Duty::AnvilOpened));
        assert_eq!(
            (r.price(100, false), r.price(20, false), r.price(1, false)),
            (Some(39), Some(17), Some(1))
        );
        let r = Rules { max_cost: None, ..rules() };
        assert_eq!(r.price(500, false), Some(500));
    }

    #[test]
    fn an_anvil_respects_requirements_and_limits() {
        let (mut book, _, _) = defaults("anvil", &|_| true);
        for e in &mut book.all {
            if e.id == "thor" {
                let e = Arc::get_mut(e).unwrap();
                e.required.push(crate::enchants::defs::Requirement {
                    key: "minecraft:power".to_owned(),
                    level: 2,
                    remove: true,
                });
            }
        }
        let list = |l: &[(&str, u32)]| l.iter().map(|(k, n)| ((*k).to_owned(), *n)).collect::<Vec<_>>();
        let mut with = Live { rules: rules(), book, ..Live::default() };
        let (before, thor) = (list(&[("minecraft:power", 1)]), ("souleco:thor", 1));
        let made = list(&[("minecraft:power", 1), thor]);
        assert_eq!(checked(&with, &before, &made, false), before, "the level is too low");
        assert_eq!(checked(&with, &before, &made, true), made, "books take it");
        let before = list(&[("minecraft:power", 2)]);
        let made = list(&[("minecraft:power", 2), thor]);
        assert_eq!(checked(&with, &before, &made, false), list(&[thor]));
        with.rules.limit = Some(2);
        let before = list(&[("minecraft:flame", 1)]);
        let made = list(&[("minecraft:flame", 1), ("minecraft:punch", 2), ("souleco:frost", 1)]);
        assert_eq!(checked(&with, &before, &made, false), made[..2]);
    }
}
