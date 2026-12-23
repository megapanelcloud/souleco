//! Which talismans an item is or holds.

use soulshale_plugin::nbt::{Compound, Nbt};
use soulshale_plugin::prelude::*;

use crate::core::lookup::{self, ITEM_KEY};
use crate::core::util::FastSet;
use crate::talismans::NAMESPACE;

/// Where the original plugin keeps the id on its items.
const OLD_KEY: &str = "talismans:talisman";
/// The namespace of a still older form, `talismans:<name>` with the level as a number.
const OLD_PREFIX: &str = "talismans:";

/// The id of the talisman an item is. Ask only for items of a talisman's type.
#[must_use]
pub fn id(stack: &ItemStack) -> Option<String> {
    if let Some(mark) = lookup::custom_id(stack.handle()) {
        return own(&mark).map(str::to_owned);
    }
    let keys = stack.data_keys().ok()?;
    if keys.iter().any(|k| k == OLD_KEY) {
        return stack.get_data::<String>(OLD_KEY).ok().flatten();
    }
    let key = keys.iter().find(|k| k.starts_with(OLD_PREFIX))?;
    let level = stack.get_data::<i32>(key).ok().flatten()?;
    Some(format!("{}_{level}", &key[OLD_PREFIX.len()..]))
}

fn own(mark: &str) -> Option<&str> {
    mark.strip_prefix(NAMESPACE)?.strip_prefix(':')
}

/// The ids of the talismans in a shulker box, in slot order.
#[must_use]
pub fn inside(stack: &ItemStack) -> Vec<String> {
    // Most boxes hold no talisman, and their content as text tells without reading it.
    let holds = stack.component("minecraft:container").is_ok_and(|c| c.contains(OLD_PREFIX));
    if !holds {
        return Vec::new();
    }
    let read = stack.to_nbt().and_then(|bytes| Compound::from_bytes(&bytes));
    read.map(|item| ids_in(&item)).unwrap_or_default()
}

fn ids_in(item: &Compound) -> Vec<String> {
    let container = component(item, "minecraft:container").and_then(Nbt::as_list).unwrap_or_default();
    container
        .iter()
        .filter_map(|entry| {
            let inner = entry.as_compound()?.get("item")?.as_compound()?;
            let data = component(inner, "minecraft:custom_data")?.as_compound()?;
            id_of(data.get("PublicBukkitValues")?.as_compound()?)
        })
        .collect()
}

fn component<'c>(item: &'c Compound, name: &str) -> Option<&'c Nbt> {
    item.get("components")?.as_compound()?.get(name)
}

/// [`id`] from the saved form of an item's persistent data.
fn id_of(data: &Compound) -> Option<String> {
    if let Some(mark) = data.get(ITEM_KEY).and_then(Nbt::as_str) {
        return own(mark).map(str::to_owned);
    }
    if let Some(id) = data.get(OLD_KEY) {
        return id.as_str().map(str::to_owned);
    }
    data.iter().find_map(|(key, value)| {
        let Nbt::Int(level) = value else {
            return None;
        };
        Some(format!("{}_{level}", key.strip_prefix(OLD_PREFIX)?))
    })
}

/// The ids in a row of stacks: talismans, and those in shulker boxes if `boxes` names their types.
pub fn all<'s>(
    stacks: impl IntoIterator<Item = &'s ItemStack>,
    kinds: &FastSet<Key>,
    boxes: &FastSet<Key>,
) -> Vec<Box<str>> {
    let mut out: Vec<Box<str>> = Vec::new();
    for stack in stacks {
        let Ok(kind) = stack.kind() else {
            continue;
        };
        let ids = if kinds.contains(&kind) {
            id(stack).into_iter().collect()
        } else if boxes.contains(&kind) {
            inside(stack)
        } else {
            continue;
        };
        for id in ids {
            // Each counts once, so one of a kind is enough to remember.
            if !out.iter().any(|known| **known == *id) {
                out.push(id.into());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(key: &str, value: Nbt) -> Compound {
        Compound::new().with(key, value)
    }

    fn head(data: Compound) -> Nbt {
        let custom = Compound::new().with("PublicBukkitValues", Nbt::Compound(data));
        let components = Compound::new().with("minecraft:custom_data", Nbt::Compound(custom));
        let item = Compound::new()
            .with("id", Nbt::String("minecraft:player_head".into()))
            .with("components", Nbt::Compound(components));
        Nbt::Compound(Compound::new().with("slot", Nbt::Int(0)).with("item", Nbt::Compound(item)))
    }

    #[test]
    fn own_and_old_marks() {
        let text = |t: &str| Nbt::String(t.into());
        assert_eq!(id_of(&data(ITEM_KEY, text("talismans:boss_1"))).as_deref(), Some("boss_1"));
        assert_eq!(id_of(&data(ITEM_KEY, text("ecoitems:boss_1"))), None);
        assert_eq!(id_of(&data(OLD_KEY, text("boss_2"))).as_deref(), Some("boss_2"));
        assert_eq!(id_of(&data("talismans:boss", Nbt::Int(3))).as_deref(), Some("boss_3"));
        assert_eq!(id_of(&data("other:boss", Nbt::Int(3))), None);
        assert_eq!(own("talismansx:a"), None);
    }

    #[test]
    fn reads_boxes() {
        let list = Nbt::List(vec![
            head(data(ITEM_KEY, Nbt::String("talismans:boss_1".into()))),
            head(data("other:key", Nbt::Int(1))),
            Nbt::Compound(Compound::new()),
            head(data(OLD_KEY, Nbt::String("immunity".into()))),
        ]);
        let components = Compound::new().with("minecraft:container", list);
        let item = Compound::new().with("components", Nbt::Compound(components));
        assert_eq!(ids_in(&item), ["boss_1", "immunity"]);
        assert!(ids_in(&Compound::new()).is_empty());
    }
}
