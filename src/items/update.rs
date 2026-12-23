//! Bringing copies of an item up to date with its definition.
//!
//! Each copy carries the [`Revision`] of the definition it was made from: a hash of the definition
//! and hashes of the texts the definition gave it. Comparing one text tells whether a copy is
//! outdated; the other hashes tell a name, lore or trim the definition gave from one a player or
//! another plugin gave since.

use soulshale_plugin::abi;
use soulshale_plugin::prelude::*;

use crate::core::lookup::{ITEM_KEY, custom_id, lent};
use crate::core::snbt::{hash, numbers};
use crate::items::definition::{Item, NAMESPACE, number};

/// The persistent data key of the revision.
pub const REV_KEY: &str = "souleco:rev";
/// Where the original plugin keeps the id, without a namespace.
const OLD_KEY: &str = "ecoitems:item";
/// Changes when this module builds items differently.
const FORMAT: &str = "1";

const NAME: &str = "minecraft:custom_name";
const LORE: &str = "minecraft:lore";
const TRIM: &str = "minecraft:trim";
const DAMAGE: &str = "minecraft:damage";
const ENCHANTMENTS: [&str; 2] = ["minecraft:enchantments", "minecraft:stored_enchantments"];

/// What an item collects while it is used: it stays, unless the definition sets it.
const KEPT: [&str; 16] = [
    "minecraft:repair_cost",
    "minecraft:container",
    "minecraft:container_loot",
    "minecraft:bundle_contents",
    "minecraft:charged_projectiles",
    "minecraft:map_id",
    "minecraft:map_decorations",
    "minecraft:dyed_color",
    "minecraft:banner_patterns",
    "minecraft:base_color",
    "minecraft:lodestone_tracker",
    "minecraft:writable_book_content",
    "minecraft:written_book_content",
    "minecraft:block_entity_data",
    "minecraft:bucket_entity_data",
    "minecraft:pot_decorations",
];

/// The definition a copy was made from: `<definition>-<name>-<lore>-<trim>`, each a hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision(String);

impl Revision {
    /// The revision of a definition with the stack it gives.
    #[must_use]
    pub fn of(definition: &str, stack: &ItemStack) -> Revision {
        let part = |component: &str| short(&own(stack, component));
        Revision::new(definition, &part(NAME), &part(LORE), &part(TRIM))
    }

    fn new(definition: &str, name: &str, lore: &str, trim: &str) -> Revision {
        let definition = hash(&format!("{FORMAT}{definition}"));
        Revision(format!("{:08x}-{name}-{lore}-{trim}", definition as u32 ^ (definition >> 32) as u32))
    }

    /// As it is stored.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.0
    }
}

/// 16 bits of a text's hash; nothing for no text.
fn short(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let h = hash(text);
    format!("{:04x}", (h ^ (h >> 16) ^ (h >> 32) ^ (h >> 48)) & 0xffff)
}

/// A component as text, empty without one.
fn own(stack: &ItemStack, component: &str) -> String {
    stack.component(component).unwrap_or_default()
}

/// Whether the text of a copy is not the one its definition gave it. A copy without a revision
/// comes from the original plugin, where a name of its own is a player's.
fn changed(revision: Option<&str>, part: usize, now: &str) -> bool {
    match revision.and_then(|r| r.split('-').nth(part)) {
        Some(then) => then != short(now),
        None => part == 1 && !now.is_empty(),
    }
}

/// The id of an item of this module, without the namespace; those the original plugin made count,
/// too.
#[must_use]
pub fn id_of(stack: abi::ItemStack) -> Option<String> {
    match custom_id(stack) {
        Some(id) => id.strip_prefix(NAMESPACE)?.strip_prefix(':').map(str::to_owned),
        None if stack == abi::item_stack::EMPTY => None,
        None => lent(stack).get_data::<String>(OLD_KEY).ok().flatten().filter(|id| !id.is_empty()),
    }
}

/// Whether a copy was made from another version of the definition.
#[must_use]
pub fn is_old(stack: &ItemStack, item: &Item) -> bool {
    stack.get_data::<String>(REV_KEY).ok().flatten().is_none_or(|r| r != item.revision.text())
}

/// The copy as the definition gives it now, with what happened to it since: wear, count, a name
/// from an anvil, more enchantments, contents and the data of other plugins.
pub fn renew(old: &ItemStack, item: &Item) -> Result<ItemStack> {
    let new = item.stack(old.count()?)?;
    let revision = old.get_data::<String>(REV_KEY)?;
    for (part, component) in [(1, NAME), (2, LORE), (3, TRIM)] {
        let now = own(old, component);
        if changed(revision.as_deref(), part, &now) {
            new.set_component(component, &now)?;
        }
    }
    if let (Some(worn), 1..) = (number(old, DAMAGE), item.max_damage) {
        new.set_component(DAMAGE, &worn.clamp(0, item.max_damage - 1).to_string())?;
    }
    for component in ENCHANTMENTS {
        let has = numbers(&own(old, component));
        let gives = numbers(&own(&new, component));
        if let Some(all) = join(has, &gives) {
            new.set_component(component, &all)?;
        }
    }
    for component in KEPT {
        let (before, now) = (own(old, component), own(&new, component));
        if !before.is_empty() && before != now && own(&item.stack, component) == plain(item, component) {
            new.set_component(component, &before)?;
        }
    }
    for key in old.data_keys()? {
        if key == ITEM_KEY || key == REV_KEY || key.starts_with("ecoitems:") {
            continue;
        }
        if let Some((kind, bytes)) = old.data(&key)? {
            new.set_data(&key, kind, &bytes)?;
        }
    }
    Ok(new)
}

/// The component an ordinary item of the material has.
fn plain(item: &Item, component: &str) -> String {
    ItemStack::new(item.kind, 1).map(|s| own(&s, component)).unwrap_or_default()
}

/// The enchantments of a copy and of its definition together, those of the definition with its
/// levels; `None` if the copy has no others.
fn join(has: Vec<(String, i64)>, gives: &[(String, i64)]) -> Option<String> {
    let more: Vec<_> = has.into_iter().filter(|(id, _)| !gives.iter().any(|(g, _)| g == id)).collect();
    if more.is_empty() {
        return None;
    }
    let all: Vec<String> = gives.iter().chain(&more).map(|(id, level)| format!("\"{id}\":{level}")).collect();
    Some(format!("{{{}}}", all.join(",")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_tell_whose_text_it_is() {
        let name = "\"Blade\"";
        let rev = Revision::new("def", &short(name), "", "");
        let text = Some(rev.text());
        assert!(!changed(text, 1, name), "still the name of the definition");
        assert!(changed(text, 1, "\"Mine\""), "renamed");
        assert!(changed(text, 1, ""), "the name was taken off");
        assert!(!changed(text, 2, "") && changed(text, 2, "[\"x\"]"));
        assert!(changed(None, 1, "\"Mine\"") && !changed(None, 2, "[\"x\"]"));
        assert_ne!(rev, Revision::new("other", &short(name), "", ""));
        assert_eq!(rev.text().len(), 8 + 1 + 4 + 2);
    }

    #[test]
    fn joins_enchantments() {
        let e = |list: &[(&str, i64)]| list.iter().map(|(n, l)| ((*n).to_owned(), *l)).collect::<Vec<_>>();
        assert_eq!(join(e(&[("a", 1)]), &e(&[("a", 5)])), None);
        assert_eq!(join(e(&[("a", 1), ("b", 2)]), &e(&[("a", 5)])).as_deref(), Some("{\"a\":5,\"b\":2}"));
        assert_eq!(join(Vec::new(), &[]), None);
    }
}
