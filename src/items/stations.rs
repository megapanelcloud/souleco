//! Recipes of furnaces, campfires, stonecutters, smithing tables, anvils and brewing stands, items
//! that repair at an anvil and items as fuel.

use std::sync::Arc;
use std::time::{Duration, Instant};

use soulshale_plugin::abi::inventories::AnvilState;
use soulshale_plugin::abi::recipes::recipe_type;
use soulshale_plugin::prelude::*;
use soulshale_plugin::{BlockState, World, event};

use crate::core::lookup::{CustomItems, lent};
use crate::core::snbt::words;
use crate::core::util::{id, lock, spot};
use crate::core::yaml::Node;
use crate::items::definition::{Item, number};
use crate::items::recipe::{Cell, Part, allowed};
use crate::items::register::Cooking;
use crate::items::update::id_of;
use crate::items::{Items, Loaded};

mod menus;

/// From how many remembered fires on old ones are forgotten.
const FIRES: usize = 256;
/// The level cost from which an anvil refuses.
const TOO_EXPENSIVE: i32 = 40;

/// A workstation besides the crafting table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Station {
    /// `furnace`.
    Furnace,
    /// `blast_furnace`.
    BlastFurnace,
    /// `smoker`.
    Smoker,
    /// `campfire`.
    Campfire,
    /// `stonecutter`.
    Stonecutter,
    /// `smithing_table`.
    SmithingTable,
    /// `anvil`.
    Anvil,
    /// `brewing_stand`.
    BrewingStand,
}

/// Every workstation with its name in the configuration, its settings for ingredients, its recipe
/// type (0: the server knows none) and its usual time.
const STATIONS: [(Station, &str, &[&str], u32, i32); 8] = [
    (Station::Furnace, "furnace", &["input"], recipe_type::SMELTING, 200),
    (Station::BlastFurnace, "blast_furnace", &["input"], recipe_type::BLASTING, 100),
    (Station::Smoker, "smoker", &["input"], recipe_type::SMOKING, 100),
    (Station::Campfire, "campfire", &["input"], recipe_type::CAMPFIRE_COOKING, 600),
    (Station::Stonecutter, "stonecutter", &["input"], recipe_type::STONECUTTING, 0),
    (
        Station::SmithingTable,
        "smithing_table",
        &["template", "base", "addition"],
        recipe_type::SMITHING_TRANSFORM,
        0,
    ),
    (Station::Anvil, "anvil", &["base", "material"], 0, 0),
    (Station::BrewingStand, "brewing_stand", &["base", "ingredient"], recipe_type::BREWING, 400),
];

impl Station {
    /// The station with a name of the configuration.
    #[must_use]
    pub fn named(name: &str) -> Option<Station> {
        STATIONS.iter().find(|s| s.1 == name).map(|s| s.0)
    }

    fn facts(self) -> &'static (Station, &'static str, &'static [&'static str], u32, i32) {
        STATIONS.iter().find(|s| s.0 == self).unwrap_or(&STATIONS[0])
    }

    /// Whether it burns fuel to turn one item into another.
    #[must_use]
    pub fn is_furnace(self) -> bool {
        matches!(self, Station::Furnace | Station::BlastFurnace | Station::Smoker)
    }

    /// The station a block is.
    fn of_block(state: BlockState) -> Option<Station> {
        let name = state.kind().and_then(Key::name).ok()?;
        match name.trim_start_matches("minecraft:") {
            "soul_campfire" => Some(Station::Campfire),
            name => Station::named(name),
        }
    }

    /// The menu it has and the slots its results are in.
    fn results(menu: &str) -> Option<(Station, std::ops::RangeInclusive<i32>)> {
        Some(match menu.trim_start_matches("minecraft:") {
            "furnace" => (Station::Furnace, 2..=2),
            "blast_furnace" => (Station::BlastFurnace, 2..=2),
            "smoker" => (Station::Smoker, 2..=2),
            "brewing_stand" => (Station::BrewingStand, 0..=2),
            _ => return None,
        })
    }
}

/// A recipe of a workstation.
#[derive(Debug)]
pub struct StationRecipe {
    /// Its key at the server.
    pub key: String,
    /// The id of the item it makes.
    pub item: Box<str>,
    /// Where.
    pub station: Station,
    /// Its ingredients in the order of the slots.
    pub parts: Vec<Option<Part>>,
    /// What it makes.
    pub result: ItemStack,
    /// Who may take the result.
    pub permission: Option<String>,
    /// The fuel a furnace has to burn.
    pub fuel: Option<Part>,
    /// The experience of cooking.
    pub xp: f32,
    /// The time in ticks.
    pub ticks: i32,
    /// The levels an anvil takes.
    pub cost: i32,
}

impl StationRecipe {
    /// Reads the recipe of an item.
    pub fn parse(
        station: Station,
        node: &Node,
        item: &Item,
        items: &CustomItems,
        note: &mut impl FnMut(String),
    ) -> Option<StationRecipe> {
        let (_, _, names, _, ticks) = station.facts();
        let mut parts = Vec::new();
        for name in *names {
            let part = Part::parse(&node.str_or(name, ""), items).unwrap_or_else(|e| {
                note(format!("`{name}`: {e}"));
                None
            });
            // An anvil also works on the base alone.
            if part.is_none() && *name != "material" {
                note(format!("the ingredient `{name}` is missing; the recipe is skipped"));
                return None;
            }
            if part.is_none() && node.has(name) && !node.str_or(name, "").trim().is_empty() {
                return None;
            }
            if station != Station::Anvil && part.as_ref().is_some_and(|p| p.amount > 1) {
                note(format!(
                    "`{name}`: only crafting tables and anvils take several items at once; the recipe is skipped"
                ));
                return None;
            }
            parts.push(part);
        }
        let fuel = match node.get("required-fuel").text().filter(|_| station.is_furnace()) {
            Some(text) => match Part::parse(&text, items) {
                Ok(Some(part)) => Some(part),
                other => {
                    let why = other.err().unwrap_or_else(|| "it is empty".to_owned());
                    note(format!("`required-fuel`: {why}; the recipe is skipped"));
                    return None;
                }
            },
            None => None,
        };
        if station == Station::BrewingStand && (node.has("required-fuel") || node.has("fuel-cost")) {
            note(
                "a brewing stand always takes blaze powder: `required-fuel` and `fuel-cost` have no effect"
                    .to_owned(),
            );
        }
        let count = u32::try_from(node.i64_or("give-amount", 1)).unwrap_or(1).clamp(1, item.stack_size());
        let time = if station == Station::BrewingStand { "brew-time" } else { "cook-time" };
        #[allow(clippy::cast_possible_truncation, reason = "experience is a small number")]
        Some(StationRecipe {
            key: format!("{}{}", super::crafting::KEYS, item.id),
            item: item.id.clone(),
            station,
            parts,
            result: item.stack(count).ok()?,
            permission: permission(node),
            fuel,
            xp: node.f64_or("experience", 0.0).clamp(0.0, 1e6) as f32,
            ticks: i32::try_from(node.i64_or(time, i64::from(*ticks))).unwrap_or(*ticks).clamp(1, 1_000_000),
            cost: i32::try_from(node.i64_or("repair-cost", 1)).unwrap_or(1).clamp(1, TOO_EXPENSIVE - 1),
        })
    }

    /// Tells the server about it; an anvil has no recipes there.
    pub fn register(&self) -> Result<()> {
        let kind = self.station.facts().3;
        if kind == 0 {
            return Ok(());
        }
        let parts: Vec<&Part> = self.parts.iter().flatten().collect();
        let exact = self.station == Station::BrewingStand;
        super::register::station(
            &self.key,
            &parts,
            &self.result,
            exact,
            Cooking { kind, xp: self.xp, ticks: self.ticks },
        )
    }

    /// Whether the stacks of the input slots are its ingredients.
    fn holds(&self, cells: &[Option<Cell>]) -> bool {
        self.parts.iter().enumerate().all(|(i, part)| match (part, cells.get(i)) {
            (Some(part), Some(Some(cell))) => part.accepts(cell),
            (None, None | Some(None)) => true,
            _ => false,
        })
    }
}

/// The permission a recipe asks for.
#[must_use]
pub fn permission(node: &Node) -> Option<String> {
    node.get("permission").text().map(|p| p.trim().to_owned()).filter(|p| !p.is_empty())
}

/// A copy of a lent stack as a [`Cell`].
fn cell(stack: soulshale_plugin::abi::ItemStack) -> Option<Cell> {
    lent(stack).try_clone().ok().and_then(Cell::of)
}

impl Loaded {
    fn at(&self, station: Station) -> impl Iterator<Item = &StationRecipe> {
        self.stations.iter().filter(move |r| r.station == station)
    }

    /// The recipe of a station that makes this stack.
    fn making(&self, station: Station, result: soulshale_plugin::abi::ItemStack) -> Option<&StationRecipe> {
        let id = id_of(result)?;
        self.at(station).find(|r| *r.item == *id)
    }
}

impl Items {
    /// Something finished cooking. The server tests ordinary ingredients by their material only, so
    /// a custom item of that material is refused here, and another fuel than the recipe asks for.
    pub(super) fn cooked(&self, e: &mut event::SmeltEvent<'_>) {
        let loaded = self.loaded();
        let Some(station) = Station::of_block(BlockState(e.state())) else {
            return;
        };
        let Some(recipe) = loaded.making(station, e.result().handle()) else {
            return;
        };
        let right_fuel = |part: &Part| {
            let at = (World(e.world()), spot(e.pos()));
            lock(&self.fires).get(&at).is_some_and(|(fuel, _)| part.is(fuel))
        };
        if !recipe.holds(&[cell(e.input().handle())]) || !recipe.fuel.as_ref().is_none_or(right_fuel) {
            e.cancel();
        }
    }

    /// A furnace is about to burn fuel. What it will cook cannot be read now, so the fuel some
    /// recipe asks for is remembered until the furnace is done with it.
    pub(super) fn burn(&self, e: &mut event::FuelBurnEvent<'_>) {
        let loaded = self.loaded();
        if let Some(ticks) = id_of(e.fuel().handle()).and_then(|id| loaded.stock.get(id.as_str())?.fuel) {
            if ticks == 0 {
                e.cancel();
                return;
            }
            e.set_burn_ticks(ticks);
        }
        if !loaded.uses.fuels {
            return;
        }
        let asked = |fuel: &Cell| loaded.stations.iter().filter_map(|r| r.fuel.as_ref()).any(|p| p.is(fuel));
        let (at, now) = ((World(e.world()), spot(e.pos())), Instant::now());
        let fuel = cell(e.fuel().handle()).filter(asked);
        let mut fires = lock(&self.fires);
        match fuel {
            Some(fuel) => {
                if fires.len() >= FIRES {
                    fires.retain(|_, (_, until)| *until > now);
                }
                // Twice the time at full speed, should the server be slow.
                let time = Duration::from_millis(100 * u64::try_from(e.burn_ticks()).unwrap_or(0) + 60_000);
                fires.insert(at, (fuel, now + time));
            }
            None => {
                fires.remove(&at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::menus::units;
    use super::*;

    #[test]
    fn names_of_stations() {
        assert_eq!(Station::named("blast_furnace"), Some(Station::BlastFurnace));
        assert_eq!(Station::named("crafting_table"), None);
        for (station, name, ..) in STATIONS {
            assert_eq!((station.facts().0, Station::named(name)), (station, Some(station)));
        }
        assert_eq!(Station::results("minecraft:brewing_stand"), Some((Station::BrewingStand, 0..=2)));
    }

    #[test]
    fn repair_takes_a_quarter_each() {
        assert_eq!(units(100, 1000, 64), 1);
        assert_eq!(units(250, 1000, 64), 1);
        assert_eq!(units(251, 1000, 64), 2);
        assert_eq!(units(999, 1000, 64), 4);
        assert_eq!(units(999, 1000, 3), 3);
        assert_eq!(units(0, 1000, 64), 0);
        assert_eq!(units(2, 3, 64), 2, "a quarter is at least one point");
        assert_eq!(units(5, 0, 64), 0);
    }
}
