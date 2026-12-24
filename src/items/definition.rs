//! Item definitions: every file of `items/` becomes a finished stack, so that giving, crafting or
//! dropping one is a copy.

use crate::core::i18n;
use std::sync::Arc;

use soulshale_plugin::item_type;
use soulshale_plugin::prelude::*;

use crate::core::files::Definition;
use crate::core::lookup::{ItemSpec, ItemTest, mark};
use crate::core::snbt;
use crate::core::text;
use crate::core::util::{FastMap, namespaced};
use crate::core::yaml::{Node, same_key};
use crate::engine::holder::Holder;
use crate::engine::trigger::SlotSet;
use crate::items::rarity::Rarities;
use crate::items::update::{REV_KEY, Revision};
use crate::module::Reload;

/// The namespace of the items.
pub const NAMESPACE: &str = "ecoitems";

/// Settings below `item:` that say how the item is made, not what it is.
const NOT_THE_ITEM: [&str; 7] =
    ["recipes", "recipe", "craftable", "crafting_permission", "shapeless", "recipe_give_amount", "item"];

/// Sections of the original that this module has no part for.
const UNSUPPORTED: [&str; 8] =
    ["block", "crop", "furniture", "part", "modular", "item.texture", "item.model", "item.definition"];

/// The options for combat values from before components: name, attribute, modifier id and the value
/// every player has without an item.
const OLD_VALUES: [(&str, &str, &str, f64); 3] = [
    ("base-damage", "minecraft:attack_damage", "minecraft:base_attack_damage", 1.0),
    ("base-attack-speed", "minecraft:attack_speed", "minecraft:base_attack_speed", 4.0),
    (
        "base-attack-range",
        "minecraft:entity_interaction_range",
        "minecraft:base_entity_interaction_range",
        3.0,
    ),
];

/// A loaded item.
pub struct Item {
    /// The id, the name of its file.
    pub id: Box<str>,
    /// One of it, marked with its id and revision.
    pub stack: ItemStack,
    /// Its material.
    pub kind: Key,
    /// Its name with colour codes.
    pub name: String,
    /// The folder below `items/` it is in.
    pub folder: Box<str>,
    /// Tells copies of this definition from older ones.
    pub revision: Revision,
    /// Its effects.
    pub holder: Arc<Holder>,
    /// Where it has to be for them.
    pub slots: SlotSet,
    /// Whether the menu shows it.
    pub in_gui: bool,
    /// Whether tab completion shows it.
    pub in_commands: bool,
    /// Its rarity.
    pub rarity: Option<Box<str>>,
    /// What repairs it at an anvil.
    pub repair: ItemTest,
    /// Whether it stays at its last point of durability.
    pub keep: bool,
    /// How long it burns.
    pub fuel: Option<i32>,
    /// Its durability, 0 without one.
    pub max_damage: i32,
    /// Whether its material places a block.
    pub places: bool,
}

impl Item {
    /// A new stack of `count`.
    pub fn stack(&self, count: u32) -> Result<ItemStack> {
        let stack = self.stack.try_clone()?;
        if count != 1 {
            stack.set_count(count)?;
        }
        Ok(stack)
    }

    /// How many fit in one stack.
    #[must_use]
    pub fn stack_size(&self) -> u32 {
        stack_size(&self.stack)
    }
}

/// How many of a stack fit in one slot.
#[must_use]
pub fn stack_size(stack: &ItemStack) -> u32 {
    number(stack, "minecraft:max_stack_size").and_then(|n| u32::try_from(n).ok()).unwrap_or(1).clamp(1, 99)
}

/// A component that is a whole number.
#[must_use]
pub fn number(stack: &ItemStack, component: &str) -> Option<i32> {
    stack.component(component).ok()?.trim().parse().ok()
}

/// The items by id.
pub type Stock = FastMap<Box<str>, Arc<Item>>;

/// Builds all items. `publish` makes those done so far known to item strings, so that the next ones
/// can be based on them.
pub fn build(
    r: &mut Reload<'_, '_>,
    definitions: &[Definition],
    rarities: &Rarities,
    publish: impl Fn(Stock),
) -> Stock {
    let mut done = Stock::default();
    let mut unsupported: Vec<String> = Vec::new();
    let mut left: Vec<(&Definition, Option<String>)> =
        definitions.iter().map(|d| (d, base_id(&d.node))).collect();
    // Usually one round for the plain ones and one for those based on them.
    while !left.is_empty() {
        let is_left = |id: &String| left.iter().any(|(d, _)| d.id == *id);
        let wait: Vec<bool> = left.iter().map(|(_, base)| base.as_ref().is_some_and(is_left)).collect();
        let stuck = !wait.contains(&false);
        publish(done.clone());
        let mut next = Vec::new();
        for ((def, base), wait) in left.into_iter().zip(wait) {
            if wait {
                if stuck {
                    r.compiler.note(&def.path, "its base items lead back to itself; skipped");
                } else {
                    next.push((def, base));
                }
                continue;
            }
            for name in UNSUPPORTED {
                if def.node.has(name) && !unsupported.iter().any(|u| u == name) {
                    unsupported.push(name.to_owned());
                }
            }
            let from = base.and_then(|b| done.get(b.as_str()).cloned());
            if let Some(item) = one(r, def, rarities, from.as_deref()) {
                done.insert(item.id.clone(), Arc::new(item));
            }
        }
        left = next;
    }
    if !unsupported.is_empty() {
        let list = unsupported.join("`, `");
        r.compiler
            .note("items", format_args!("`{list}` is not supported and has no effect (see docs/items.md)"));
    }
    publish(done.clone());
    done
}

/// The item of this module an item is based on.
fn base_id(node: &Node) -> Option<String> {
    let spec = ItemSpec::parse(&node.str_or("item.item", "")).ok()?;
    spec.entries().iter().find(|e| e.id.0 == NAMESPACE).map(|e| e.id.1.clone())
}

fn one(r: &mut Reload<'_, '_>, def: &Definition, rarities: &Rarities, from: Option<&Item>) -> Option<Item> {
    let (at, node) = (def.path.as_str(), &def.node);
    let section = node.get("item");
    let base = section.str_or("item", "");
    let spec = ItemSpec::parse(&base).unwrap_or_default();
    let Some(entry) = spec.entry(&r.compiler.engine.items) else {
        r.compiler.note(at, format_args!("the base item `{base}` does not exist; skipped"));
        return None;
    };
    let rarity = node.get("rarity").text().or_else(|| entry.arg("rarity").map(str::to_owned));
    let Some(stack) = spec.build(&r.compiler.engine.items) else {
        r.compiler.note(at, format_args!("the options of `{base}` are not all valid; skipped"));
        return None;
    };
    let mut problem = |what: &str| r.compiler.note(at, what);
    stack.set_count(1).map_err(|e| problem(&e.to_string())).ok()?;
    let kind = stack.kind().ok()?;

    let rarity = rarities.of(rarity.as_deref(), &mut problem);
    let lines = rarities.lore(rarity.as_deref());
    let name = section.str_or("name", &section.str_or("display-name", &def.id));
    for (component, value) in components(node, kind, &lines) {
        if let Err(e) = stack.set_component(&component, &value) {
            problem(&format!("the component {component}: {e}"));
        }
    }

    let mut what = snbt::from_node(&described(section));
    what.push_str(&snbt::from_node(&Node::List(old_values(node))));
    what.push_str(&base);
    what.push_str(&lines.join("\n"));
    if let Some(from) = from {
        what.push_str(from.revision.text());
    }
    let revision = Revision::of(&what, &stack);
    let marked = mark(&stack, &format!("{NAMESPACE}:{}", def.id))
        .and_then(|()| stack.put_data(REV_KEY, revision.text().to_owned()));
    if let Err(e) = marked {
        problem(&e.to_string());
        return None;
    }

    let slots = match node.get("slot") {
        Node::Null => SlotSet::parse("mainhand"),
        slot => SlotSet::parse(&slot.strings().join(",")),
    };
    let slots = slots.unwrap_or_else(|e| {
        problem(&format!("slot: {e}"));
        SlotSet::default()
    });
    let holder = r.holder(&format!("{NAMESPACE}:{}", def.id), at, node);
    let repair = r.compiler.items(&format!("{at}, repair-items"), node.get("repair-items"));
    let folder = def.path.trim_start_matches("items/items").trim_start_matches('/');
    Some(Item {
        id: def.id.as_str().into(),
        kind,
        name,
        folder: folder.rsplit_once('/').map_or("", |(f, _)| f).into(),
        revision,
        holder,
        slots,
        in_gui: !node.bool_or("exclude-from-gui", false),
        in_commands: !node.bool_or("exclude-from-commands", false),
        rarity: rarity.map(Into::into),
        repair,
        keep: node.bool_or("keep-when-broken", false),
        fuel: node.get("fuel.burn-ticks").as_i64().map(|t| i32::try_from(t).unwrap_or(0).max(0)),
        max_damage: number(&stack, "minecraft:max_damage").unwrap_or(0).max(0),
        places: item_type(kind).is_ok_and(|t| t.block_state != soulshale_plugin::abi::block_state::NONE),
        stack,
    })
}

/// What of `item:` makes the stack.
fn described(section: &Node) -> Node {
    Node::Map(
        section.map().iter().filter(|(k, _)| !NOT_THE_ITEM.iter().any(|n| same_key(n, k))).cloned().collect(),
    )
}

/// The components a definition sets, in the order they are set.
fn components(node: &Node, kind: Key, rarity: &[String]) -> Vec<(String, String)> {
    let section = node.get("item");
    let old = old_values(node);
    let mut out: Vec<(String, String)> = Vec::new();
    for (key, value) in section.get("components").map() {
        let key = namespaced(&key.replace('-', "_"));
        let value = match value {
            Node::List(entries) if key == "minecraft:attribute_modifiers" => {
                Node::List(old.iter().chain(entries).cloned().collect())
            }
            other => other.clone(),
        };
        out.push((key, snbt::from_node(&value)));
    }
    let set = |out: &[(String, String)], name: &str| out.iter().any(|(k, _)| k == name);
    if !old.is_empty() && !set(&out, "minecraft:attribute_modifiers") {
        out.push(("minecraft:attribute_modifiers".to_owned(), snbt::from_node(&Node::List(old))));
    }
    let mut meta = ItemMeta::new();
    let language = i18n::items();
    if let Some(name) = section.get("name").text() {
        // A potion or written book shows its own name in place of the item name.
        let own = kind.name().is_ok_and(|k| {
            k.ends_with("potion") || k.ends_with("tipped_arrow") || k.ends_with("written_book")
        });
        if own && !section.has("display-name") {
            meta = meta.name(text::item(&language.tr(&name)));
        } else if !set(&out, "minecraft:item_name") {
            meta = meta.item_name(text::colored(&language.tr(&name)));
        }
    }
    if let Some(name) = section.get("display-name").text() {
        meta = meta.name(text::item(&language.tr(&name)));
    }
    let lore = section.get("lore").strings();
    if !lore.is_empty() || !rarity.is_empty() {
        meta = meta.lore(lore.iter().chain(rarity).map(|l| text::item(&language.tr(l))));
    }
    out.extend(meta.components().into_iter().map(|(k, v)| (namespaced(&k), v)));
    out
}

/// The attribute modifiers for `base-damage` and its like: these are totals, so the value every
/// player has is taken off, and each replaces the value of the material.
fn old_values(node: &Node) -> Vec<Node> {
    let set: Vec<String> = node
        .get("item.components.attribute_modifiers")
        .list()
        .iter()
        .map(|m| namespaced(&m.str_or("type", "")))
        .collect();
    OLD_VALUES
        .iter()
        .filter(|(_, attribute, ..)| !set.iter().any(|s| s == attribute))
        .filter_map(|(option, attribute, id, own)| {
            let total = node.get(option).as_f64()?;
            let text = |v: &str| Node::Str(v.into());
            Some(Node::Map(vec![
                ("type".into(), text(attribute)),
                ("id".into(), text(id)),
                ("amount".into(), Node::Float(total - own)),
                ("operation".into(), text("add_value")),
                ("slot".into(), text("mainhand")),
            ]))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_combat_values_become_modifiers() {
        let node = Node::parse(
            "base-damage: 12\nbase-attack-speed: 1.5\nitem:\n  components:\n    attribute_modifiers:\n\
             \x20     - type: attack_speed\n        amount: 1\n",
        )
        .unwrap();
        let old = old_values(&node);
        assert_eq!(old.len(), 1, "the component already sets the speed");
        assert_eq!(old[0].str_or("type", ""), "minecraft:attack_damage");
        assert!((old[0].f64_or("amount", 0.0) - 11.0).abs() < 1e-9);
    }

    #[test]
    fn recipes_do_not_change_the_revision() {
        let a = Node::parse("item:\n  name: x\n  recipes:\n    give-amount: 1").unwrap();
        let b = Node::parse("item:\n  name: x\n  recipes:\n    give-amount: 2\n  craftable: true").unwrap();
        assert_eq!(described(a.get("item")), described(b.get("item")));
        assert_ne!(described(a.get("item")), Node::Map(Vec::new()));
    }

    #[test]
    fn finds_the_base() {
        let base = |t: &str| base_id(&Node::parse(&format!("item:\n  item: {t}")).unwrap());
        assert_eq!(base("ecoitems:mithril glint"), Some("mithril".to_owned()));
        assert_eq!(base("iron_sword"), None);
    }
}
