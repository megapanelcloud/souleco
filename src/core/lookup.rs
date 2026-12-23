//! Item strings: `iron_sword 2 sharpness:5 hide_attributes`, `player_head texture:<value>`,
//! `ecoitems:mithril ? diamond` (the first that exists), and the item tests of filters, targets
//! and recipes (`*iron_sword`, `#items_swords`).
//!
//! Every custom item of this plugin carries one text in its persistent data under [`ITEM_KEY`]:
//! `<namespace>:<id>`, e.g. `ecoitems:mithril`. That one read tells what an item is.

use std::mem::ManuallyDrop;
use std::sync::{Arc, RwLock};

use soulshale_plugin::{
    Color, DataHolder as _, Effect, ItemMeta, ItemStack, Key, Potion, Profile, Uuid, abi, raw, tag_entries,
};

use crate::core::util::{FastSet, namespaced, read, write};
use crate::core::{snbt, text};

mod test;

pub use test::ItemTest;
pub use test::tag_keys;

mod entry;

pub use entry::Entry;

/// The persistent data key that marks a custom item.
pub const ITEM_KEY: &str = "souleco:item";

/// Something that makes custom items for a namespace.
pub trait ItemProvider: Send + Sync {
    /// A new item with that id, `None` when there is none.
    fn build(&self, id: &str) -> Option<ItemStack>;
    /// Whether the id exists.
    fn exists(&self, id: &str) -> bool;
}

/// The custom item namespaces of the running plugin.
#[derive(Default)]
pub struct CustomItems(RwLock<Vec<(&'static str, Arc<dyn ItemProvider>)>>);

impl CustomItems {
    /// Adds or replaces the provider of a namespace.
    pub fn register(&self, namespace: &'static str, provider: Arc<dyn ItemProvider>) {
        let mut all = write(&self.0);
        all.retain(|(n, _)| *n != namespace);
        all.push((namespace, provider));
    }

    fn provider(&self, namespace: &str) -> Option<Arc<dyn ItemProvider>> {
        read(&self.0).iter().find(|(n, _)| *n == namespace).map(|(_, p)| Arc::clone(p))
    }

    /// Whether `namespace:id` is a custom item.
    #[must_use]
    pub fn exists(&self, namespace: &str, id: &str) -> bool {
        self.provider(namespace).is_some_and(|p| p.exists(id))
    }
}

/// A lent stack handle (from an event) with the methods of [`ItemStack`]; it is not released.
#[must_use]
pub fn lent(stack: abi::ItemStack) -> ManuallyDrop<ItemStack> {
    ManuallyDrop::new(ItemStack::from_handle(stack))
}

/// The custom item id of a stack (`ecoitems:mithril`), `None` for an ordinary item.
#[must_use]
pub fn custom_id(stack: abi::ItemStack) -> Option<String> {
    if stack == abi::item_stack::EMPTY {
        return None;
    }
    lent(stack).get_data::<String>(ITEM_KEY).ok().flatten().filter(|t| !t.is_empty())
}

/// Marks a stack as a custom item.
pub fn mark(stack: &ItemStack, id: &str) -> soulshale_plugin::Result<()> {
    stack.put_data(ITEM_KEY, id.to_owned())
}

/// The registry id of a status effect; the names Bukkit used before 1.20.5 work too.
#[must_use]
pub fn effect_id(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let modern = match lower.as_str() {
        "slow" => "slowness",
        "fast_digging" => "haste",
        "slow_digging" => "mining_fatigue",
        "increase_damage" => "strength",
        "heal" => "instant_health",
        "harm" => "instant_damage",
        "jump" => "jump_boost",
        "confusion" => "nausea",
        "damage_resistance" => "resistance",
        other => other,
    };
    namespaced(modern)
}

/// An item string with its fallbacks (`a ? b`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemSpec(Vec<Entry>);

impl ItemSpec {
    /// Parses an item string. An empty text or `air` is an empty spec.
    pub fn parse(text: &str) -> Result<ItemSpec, String> {
        let mut entries = Vec::new();
        for part in text.split(" ? ") {
            entries.extend(Entry::parse(part)?);
        }
        Ok(ItemSpec(entries))
    }

    /// Whether it stands for no item.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The alternatives.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.0
    }

    /// The first alternative that exists.
    #[must_use]
    pub fn entry(&self, items: &CustomItems) -> Option<&Entry> {
        self.0.iter().find(|e| {
            if items.provider(&e.id.0).is_some() {
                items.exists(&e.id.0, &e.id.1)
            } else {
                ItemStack::of(&format!("{}:{}", e.id.0, e.id.1), 1).is_ok_and(|s| !s.is_empty())
            }
        })
    }

    /// Makes the first alternative that exists.
    #[must_use]
    pub fn build(&self, items: &CustomItems) -> Option<ItemStack> {
        self.0.iter().find_map(|e| e.build(items).filter(|s| !s.is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::entry::texture_id;
    use super::*;

    fn one(text: &str) -> Entry {
        Entry::parse(text).unwrap().unwrap()
    }

    #[test]
    fn parses_item_strings() {
        let e = one("iron_sword 2 sharpness:5 unbreaking hide_attributes name:\"&aMy sword\"");
        assert_eq!(e.id, ("minecraft".into(), "iron_sword".into()));
        assert_eq!(e.amount, 2);
        assert_eq!(e.enchants, [("sharpness".into(), 5), ("unbreaking".into(), 1)]);
        assert_eq!(e.flags, ["hide_attributes"]);
        assert_eq!(e.arg("name"), Some("&aMy sword"));
        let e = one("*diamond_axe");
        assert!(e.wildcard && e.id.1 == "diamond_axe");
        let e = one("ecoitems:mithril 2");
        assert_eq!((e.id.0.as_str(), e.id.1.as_str(), e.amount), ("ecoitems", "mithril", 2));
        assert_eq!(one("diamond:32").amount, 32);
        assert_eq!(one("ecoitems:mithril:5").amount, 5);
        assert_eq!(one("diamond 5000").amount, 99);
        assert_eq!(one("bow souleco:razor:3").enchants, [("souleco:razor".into(), 3)]);
        assert_eq!(one("player_head texture:AbC=").arg("texture"), Some("AbC="));
        let e = one("cooked_beef glint item_name:\"Enchanted Steak\"");
        assert_eq!((e.arg("item_name"), e.enchants.len()), (Some("Enchanted Steak"), 0));
        assert_eq!(Entry::parse("").unwrap(), None);
        assert_eq!(Entry::parse("air").unwrap(), None);
        assert!(Entry::parse("a:b:c").is_err());
    }

    #[test]
    fn parses_fallbacks() {
        let spec = ItemSpec::parse("ecoitems:mithril 2 ? diamond 64").unwrap();
        assert_eq!(spec.entries().len(), 2);
        assert_eq!(spec.entries()[1].amount, 64);
        assert!(ItemSpec::parse("").unwrap().is_empty());
    }

    #[test]
    fn old_effect_names() {
        assert_eq!(effect_id("FAST_DIGGING"), "minecraft:haste");
        assert_eq!(effect_id("speed"), "minecraft:speed");
        assert_eq!(texture_id("a").to_u128(), texture_id("a").to_u128());
        assert_ne!(texture_id("a").to_u128(), texture_id("b").to_u128());
    }
}
