//! The talisman bag: its settings and layout, how it is stored, and its menu.
//!
//! The items are kept in the player's own persistent data. The server saves that in one file
//! together with the inventory, so whatever happens to the server, an item is in the bag or in
//! the inventory, never in both and never in none. What the menu shows is stored after every click
//! before anything else can happen to the player.

use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::services::Economy;
use soulshale_plugin::{Sender, abi};

use crate::core::expr::{Num, Var, Vars};
use crate::core::gui::{self, Click, Page};
use crate::core::lookup::{self, CustomItems, ItemSpec};
use crate::core::util::nice;
use crate::core::yaml::Node;
use crate::core::{files, text};
use crate::talismans::Talismans;

mod menu;
mod price;

use price::Price;

/// The items in the bag.
const ITEMS: &str = "souleco:talisman_bag";
/// The slots a player bought.
pub const SLOTS: &str = "souleco:talisman_bag_slots";
/// The size of a bag without a limit, as the original plugin counts it.
pub const UNLIMITED: u32 = 10_000;
/// The rows of the biggest menu.
const ROWS: usize = 6;

/// The size with the slots bought.
#[must_use]
pub fn total(base: u32, bought: u32) -> u32 {
    if base >= UNLIMITED { base } else { base.saturating_add(bought).min(UNLIMITED) }
}

/// The settings of the bag, below `bag` in `config.yml`.
#[derive(Default)]
pub struct Bag {
    title: String,
    /// The size for everyone; 0 to ask for permissions.
    pub size: u32,
    /// `item` and `lore` of the slots a player does not have.
    blocked: Node,
    close: Option<(Vec<u32>, Node)>,
    upgrade: Option<Upgrade>,
    custom: Vec<Custom>,
    /// The bag's slots in a menu of one to six rows.
    slots: [Vec<u32>; ROWS],
}

/// The button that buys slots.
struct Upgrade {
    at: Vec<u32>,
    icon: Node,
    max_icon: Node,
    max_size: u32,
    price: Price,
}

/// An item with commands.
struct Custom {
    at: Vec<u32>,
    icon: Node,
    commands: Vec<(Click, Vec<String>)>,
}

/// The slots of `location` or `locations`.
fn places(node: &Node) -> Vec<u32> {
    let one = |n: &Node| gui::slot_at(n.i64_or("row", 0), n.i64_or("column", 0));
    if node.has("locations") {
        node.get("locations").list().iter().filter_map(one).collect()
    } else {
        one(node.get("location")).into_iter().collect()
    }
}

/// An `item` and `lore` node for [`gui::icon`] from two settings.
fn icon_node(item: &Node, lore: &Node) -> Node {
    Node::Map(vec![("item".into(), item.clone()), ("lore".into(), lore.clone())])
}

/// The first of two nodes that is given.
fn either<'n>(first: &'n Node, second: &'n Node) -> &'n Node {
    if *first == Node::Null { second } else { first }
}

/// The free slots of a menu with `rows` rows.
fn free_slots(rows: u32, taken: &[u32]) -> Vec<u32> {
    (0..rows * 9).filter(|slot| !taken.contains(slot)).collect()
}

impl Bag {
    /// Reads the settings and notes what is wrong with them.
    pub fn read(node: &Node, items: &CustomItems, note: &mut impl FnMut(String)) -> Bag {
        let mut check = |name: &str, node: &Node| {
            let text = node.str_or("item", "");
            match ItemSpec::parse(&text) {
                Ok(spec) if spec.entry(items).is_some() => {}
                Ok(_) => note(format!("{name}: there is no item `{text}`")),
                Err(e) => note(format!("{name}: {e}")),
            }
        };
        let blocked = icon_node(node.get("blocked-item"), node.get("blocked-item-lore"));
        check("bag.blocked-item", &blocked);
        let close = node.bool_or("close.enabled", false).then(|| {
            let close = node.get("close");
            check("bag.close", close);
            (places(close), close.clone())
        });
        let upgrade = node.bool_or("upgrade.enabled", false).then(|| {
            let up = node.get("upgrade");
            let max_icon = icon_node(
                either(up.get("max-item"), up.get("item")),
                either(up.get("max-lore"), up.get("lore")),
            );
            check("bag.upgrade", up);
            check("bag.upgrade.max-item", &max_icon);
            let mut at = places(up);
            if at.is_empty() {
                at.push(8);
            }
            Upgrade {
                at,
                icon: icon_node(up.get("item"), up.get("lore")),
                max_icon,
                max_size: u32::try_from(up.i64_or("max-size", 27)).unwrap_or(0),
                price: Price::read(up.get("price")),
            }
        });
        let mut custom = Vec::new();
        for (i, slot) in node.get("custom-slots").list().iter().enumerate() {
            check(&format!("bag.custom-slots, entry {}", i + 1), slot);
            custom.push(Custom {
                at: places(slot),
                icon: slot.clone(),
                commands: [
                    (Click::Left, "left-click"),
                    (Click::Right, "right-click"),
                    (Click::ShiftLeft, "shift-left-click"),
                    (Click::ShiftRight, "shift-right-click"),
                ]
                .into_iter()
                .map(|(click, key)| (click, slot.get(key).strings()))
                .filter(|(_, commands)| !commands.is_empty())
                .collect(),
            });
        }
        if let Some(e) = upgrade.as_ref().and_then(|u| u.price.wrong(node.get("upgrade.price"))) {
            note(e);
        }
        let mut taken: Vec<u32> = custom.iter().flat_map(|c| c.at.clone()).collect();
        taken.extend(close.iter().flat_map(|(at, _)| at));
        taken.extend(upgrade.iter().flat_map(|u| &u.at));
        let mut rows = 0;
        Bag {
            title: node.str_or("title", "Talisman Bag"),
            size: u32::try_from(node.i64_or("size", 0)).unwrap_or(0).min(UNLIMITED),
            blocked,
            close,
            upgrade,
            custom,
            slots: std::array::from_fn(|_| {
                rows += 1;
                free_slots(rows, &taken)
            }),
        }
    }

    /// How many slots a menu can show.
    #[must_use]
    pub fn most(&self) -> usize {
        self.slots.last().map_or(0, Vec::len)
    }

    /// The rows of the menu for a bag of a size: as few as show all of it, and enough for the
    /// upgrade button.
    fn rows(&self, size: u32) -> usize {
        let button = self.upgrade.iter().flat_map(|u| &u.at).max().map_or(1, |slot| *slot as usize / 9 + 1);
        (button.clamp(1, ROWS)..ROWS)
            .find(|rows| self.slots.get(rows - 1).is_some_and(|s| s.len() >= size as usize))
            .unwrap_or(ROWS)
    }

    /// The size up to which slots can be bought.
    fn cap(&self, upgrade: &Upgrade) -> u32 {
        upgrade.max_size.min(u32::try_from(self.most()).unwrap_or(0))
    }
}

/// Packs saved items: a version, then each with its length.
fn pack(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + items.iter().map(|i| i.len() + 4).sum::<usize>());
    out.push(1);
    for item in items {
        out.extend(u32::try_from(item.len()).unwrap_or(0).to_le_bytes());
        out.extend(item);
    }
    out
}

/// Reads [`pack`] back; `None` for something else, which must then be left alone.
fn unpack(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let (1, mut rest) = bytes.split_first().map(|(version, rest)| (*version, rest))? else {
        return None;
    };
    let mut out = Vec::new();
    while !rest.is_empty() {
        let (length, tail) = rest.split_first_chunk::<4>()?;
        let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
        out.push(tail.get(..length)?.to_vec());
        rest = tail.get(length..)?;
    }
    Some(out)
}

/// The saved items of a player's bag.
fn stored(ctx: &Ctx<'_>, player: Uuid) -> Result<Vec<Vec<u8>>> {
    match ctx.entity(player).get_data::<Vec<u8>>(ITEMS)? {
        None => Ok(Vec::new()),
        Some(bytes) => unpack(&bytes).ok_or_else(|| {
            let name = Player::new(player).name().unwrap_or_default();
            Error::msg(format!("the talisman bag of {name} cannot be read and is left as it is"))
        }),
    }
}

/// The first items of a bag, as many as work or can be shown.
pub fn first(ctx: &Ctx<'_>, player: Uuid, count: usize) -> Result<Vec<ItemStack>> {
    let mut out = Vec::new();
    for bytes in stored(ctx, player)?.iter().take(count) {
        out.extend(ItemStack::from_nbt(bytes).ok().filter(|s| !s.is_empty()));
    }
    Ok(out)
}

/// The slots a player bought.
pub fn bought(ctx: &Ctx<'_>, player: Uuid) -> u32 {
    let saved = ctx.entity(player).get_data::<i32>(SLOTS).ok().flatten();
    saved.and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

/// Sets the slots a player bought.
pub fn set_bought(ctx: &Ctx<'_>, player: Uuid, slots: u32) -> Result<()> {
    ctx.entity(player).put_data(SLOTS, i32::try_from(slots).unwrap_or(i32::MAX))
}

impl Talismans {}

/// Reads the built-in settings, for tests and as a fallback.
#[must_use]
pub fn default_settings() -> Node {
    Node::parse(files::default_text("talismans/config.yml")).unwrap_or_default()
}

/// The number of a permission such as `talismans.bagsize.27`: the highest from `most` down that
/// `has` grants, `None` without one.
pub fn highest(most: u32, has: impl Fn(u32) -> bool) -> Option<u32> {
    (0..=most).rev().find(|n| has(*n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bag(change: &str) -> Bag {
        let Node::Map(mut all) = default_settings().get("bag").clone() else {
            panic!("no default bag");
        };
        let Ok(Node::Map(own)) = Node::parse(change) else {
            panic!("{change}");
        };
        for (key, value) in own {
            all.retain(|(k, _)| *k != key);
            all.push((key, value));
        }
        // Items cannot be looked up without a server; only the layout matters here.
        Bag::read(&Node::Map(all), &CustomItems::default(), &mut |_| {})
    }

    #[test]
    fn sizes() {
        assert_eq!(total(9, 3), 12);
        assert_eq!(total(UNLIMITED, 3), UNLIMITED);
        assert_eq!(total(9, u32::MAX), UNLIMITED);
        assert_eq!(highest(54, |n| n == 9 || n == 27), Some(27));
        assert_eq!(highest(54, |n| n == 0), Some(0));
        assert_eq!(highest(54, |_| false), None);
    }

    #[test]
    fn packs_items() {
        let items = vec![vec![1, 2, 3], Vec::new(), vec![9; 300]];
        assert_eq!(unpack(&pack(&items)), Some(items));
        assert_eq!(unpack(&pack(&[])), Some(Vec::new()));
        assert_eq!(unpack(&[]), None);
        assert_eq!(unpack(&[2, 0, 0, 0, 0]), None);
        assert_eq!(unpack(&[1, 5, 0, 0, 0, 1]), None);
        assert_eq!(unpack(&[1, 5, 0]), None);
    }

    #[test]
    fn rows_follow_the_size() {
        let plain = bag("{}");
        assert_eq!([0, 9, 10, 54, UNLIMITED].map(|s| plain.rows(s)), [1, 1, 2, 6, 6]);
        assert_eq!(plain.most(), 54);
        // Bag slots move around buttons.
        let close = bag("close: {enabled: true, item: barrier, location: {row: 1, column: 5}}");
        assert_eq!(close.rows(9), 2);
        assert_eq!(close.slots[0], [0, 1, 2, 3, 5, 6, 7, 8]);
        assert_eq!(close.most(), 53);
        let up = bag("upgrade: {enabled: true, item: emerald, max-size: 99, location: {row: 3, column: 1}}");
        assert_eq!(up.rows(1), 3);
        assert_eq!(up.upgrade.as_ref().map(|u| up.cap(u)), Some(53));
        let custom =
            bag("custom-slots: [{item: arrow, locations: [{row: 1, column: 1}, {row: 6, column: 9}]}]");
        assert_eq!((custom.slots[0].len(), custom.most()), (8, 52));
    }

    #[test]
    fn prices() {
        let price = |text: &str| Price::read(&Node::parse(text).unwrap());
        let coins = price("{value: '%slot% * 1000', type: coins, display: '&a$%value%'}");
        assert_eq!(coins.of(10).to_bits(), 10_000f64.to_bits());
        assert_eq!(coins.show(2), "&a$2000");
        assert!(!coins.levels && coins.currency.is_empty());
        assert!(price("{value: 3, type: levels}").levels);
        assert_eq!(price("{value: 3, type: Gems}").currency, "gems");
        let node = Node::parse("{value: 3, type: xp}").unwrap();
        assert!(Price::read(&node).wrong(&node).is_some());
    }
}
