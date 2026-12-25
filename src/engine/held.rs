//! What a mob or a block only held, as opposed to its loot: the drop events list both together,
//! and no effect may multiply or change what somebody put in there before.

use std::sync::Mutex;

use soulshale_plugin::prelude::*;

use crate::core::util::{self, FastMap, Id, lock};

/// The equipment a mob may wear or hold, picked-up items included.
const EQUIPMENT: [&str; 8] = [
    "weapon.mainhand",
    "weapon.offhand",
    "armor.head",
    "armor.chest",
    "armor.legs",
    "armor.feet",
    "armor.body",
    "saddle",
];

/// What a dying mob carried.
pub struct Carried {
    items: Vec<(Key, u32)>,
    /// The only item that can be loot, for a mob whose load cannot be read.
    only: Option<Key>,
}

/// The mobs between their death and their drops. The server removes the equipment before the drop
/// event, so what they carry is read at their death.
pub struct Dying {
    carried: Mutex<FastMap<Id, Carried>>,
    enderman: Key,
    ender_pearl: Key,
    chest: Key,
}

impl Dying {
    /// An empty list.
    pub fn new() -> Result<Dying> {
        Ok(Dying {
            carried: Mutex::default(),
            enderman: Key::of("minecraft:enderman")?,
            ender_pearl: Key::of("minecraft:ender_pearl")?,
            chest: Key::of("minecraft:chest")?,
        })
    }

    /// Notes what a mob carries as it dies. A mob that cannot be read is not noted.
    pub fn remember(&self, ctx: &Ctx<'_>, mob: Uuid, kind: Key) {
        let Ok(mut items) = self.load(ctx, mob) else {
            return;
        };
        items.retain(|(_, count)| *count > 0);
        // An enderman's block is no slot: only its pearls are loot.
        let only = (kind == self.enderman).then_some(self.ender_pearl);
        let mut carried = lock(&self.carried);
        // Every death is followed by its drops; this only bounds a list that is not.
        if carried.len() >= 256 {
            carried.clear();
        }
        carried.insert(util::id(mob), Carried { items, only });
    }

    /// What a mob carried; `None` if that is not known.
    pub fn take(&self, mob: Uuid) -> Option<Carried> {
        lock(&self.carried).remove(&util::id(mob))
    }

    fn load(&self, ctx: &Ctx<'_>, mob: Uuid) -> Result<Vec<(Key, u32)>> {
        let entity = ctx.entity(mob);
        let mut items = Vec::new();
        let mut add = |stack: ItemStack| -> Result<()> {
            if !stack.is_empty() {
                items.push((stack.kind()?, stack.count()?));
            }
            Ok(())
        };
        for slot in EQUIPMENT {
            add(entity.slot(slot)?)?;
        }
        // Inventories of piglins and the like, and the chest of a donkey, mule or llama; a mob
        // without them has no such slot.
        for i in 0..8 {
            let Ok(stack) = entity.slot(&format!("mob.inventory.{i}")) else {
                break;
            };
            add(stack)?;
        }
        let mut chested = false;
        for i in 0..15 {
            let Ok(stack) = entity.slot(&format!("horse.{i}")) else {
                break;
            };
            chested = true;
            add(stack)?;
        }
        // The chest itself drops as well.
        if chested {
            items.push((self.chest, 1));
        }
        Ok(items)
    }
}

/// How many items of each drop were carried. The server lists what a mob carried behind its loot,
/// so the count is taken from the end.
fn held_counts<K: Copy + PartialEq>(drops: &[(K, u32)], carried: &[(K, u32)], only: Option<K>) -> Vec<u32> {
    let mut owed = carried.to_vec();
    let mut held = vec![0; drops.len()];
    for (out, &(kind, count)) in held.iter_mut().zip(drops).rev() {
        if only.is_some_and(|k| k != kind) {
            *out = count;
            continue;
        }
        for (_, left) in owed.iter_mut().filter(|(k, _)| *k == kind) {
            let taken = (*left).min(count - *out);
            *left -= taken;
            *out += taken;
        }
    }
    held
}

/// How many items of each drop the mob carried.
pub fn counts(drops: &[ItemStack], carried: &Carried) -> Vec<u32> {
    let sized: Vec<(Key, u32)> =
        drops.iter().map(|d| (d.kind().unwrap_or(Key::NONE), d.count().unwrap_or(0))).collect();
    held_counts(&sized, &carried.items, carried.only)
}

/// The drops of a mob as loot and carried items. Without knowing what it carried, nothing counts
/// as loot.
pub fn split(drops: Vec<ItemStack>, carried: Option<&Carried>) -> (Vec<ItemStack>, Vec<ItemStack>) {
    let Some(carried) = carried else {
        return (Vec::new(), drops);
    };
    let counts = counts(&drops, carried);
    let (mut loot, mut held) = (Vec::new(), Vec::new());
    for (stack, taken) in drops.into_iter().zip(counts) {
        let count = stack.count().unwrap_or(0);
        if taken == 0 {
            loot.push(stack);
            continue;
        }
        if taken >= count {
            held.push(stack);
            continue;
        }
        match stack.try_clone() {
            Ok(part) if part.set_count(taken).is_ok() && stack.set_count(count - taken).is_ok() => {
                held.push(part);
                loot.push(stack);
            }
            _ => held.push(stack),
        }
    }
    (loot, held)
}

#[cfg(test)]
mod tests {
    use super::held_counts;

    #[test]
    fn a_donkeys_chest_is_not_loot() {
        let drops = [("leather", 2), ("shulker_shell", 64), ("shulker_shell", 3), ("chest", 1)];
        let carried = [("shulker_shell", 64), ("shulker_shell", 3), ("chest", 1)];
        assert_eq!(held_counts(&drops, &carried, None), [0, 64, 3, 1]);
    }

    #[test]
    fn loot_of_the_same_kind_stays_loot() {
        // A zombie that picked up one flesh: its own two are loot, however the stacks are cut.
        assert_eq!(held_counts(&[("flesh", 2), ("flesh", 1)], &[("flesh", 1)], None), [0, 1]);
        assert_eq!(held_counts(&[("flesh", 3)], &[("flesh", 1)], None), [1]);
        assert_eq!(held_counts(&[("shulker_shell", 1)], &[], None), [0]);
    }

    #[test]
    fn only_pearls_of_an_enderman_are_loot() {
        let drops = [("ender_pearl", 1), ("melon", 1)];
        assert_eq!(held_counts(&drops, &[], Some("ender_pearl")), [0, 1]);
    }
}
