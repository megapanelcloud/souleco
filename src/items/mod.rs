//! Custom items: definitions, recipes, rarities, loot, a menu and dialogs.
//!
//! A reload builds everything into one [`Loaded`], which replaces the old one at once; handlers
//! take a reference to it and never wait for a reload. Handlers without anything to do in the
//! loaded configuration are at rest.

pub mod browser;
pub mod commands;
pub mod crafting;
pub mod definition;
pub mod dialog;
pub mod live;
pub mod loot;
pub mod rarity;
pub mod recipe;
pub mod register;
pub mod stations;
pub mod template;
pub mod update;

use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use soulshale_plugin::abi::commands::permission_default;
use soulshale_plugin::prelude::*;
use soulshale_plugin::{Subscription, World, event, raw};

use crate::core::files::{self, Definition};
use crate::core::lang::Lang;
use crate::core::lookup::{ItemProvider, ItemSpec};
use crate::core::rest::Switch;
use crate::core::util::{FastMap, FastSet, Id, Spot, failed, id, lock, read, write};
use crate::core::yaml::Node;
use crate::engine::holder::{Active, Holder};
use crate::engine::trigger::{Slot, SlotSet};
use crate::engine::{Engine, Query, Source};
use crate::items::browser::Browser;
use crate::items::definition::{Item, NAMESPACE, Stock};
use crate::items::dialog::{Dialog, Dialogs};
use crate::items::loot::Loot;
use crate::items::rarity::Rarities;
use crate::items::recipe::{Cell, Part, Recipe, Recipes};
use crate::items::stations::{Station, StationRecipe, permission};
use crate::items::update::{id_of, is_old};
use crate::module::{Module, Reload, Setup};

mod events;
mod load;
pub(crate) mod tools;

use events::handlers;
use load::definitions;
use load::uses;

/// Everything a reload reads.
#[derive(Default)]
pub struct Loaded {
    /// The items by id.
    pub stock: Stock,
    /// The crafting recipes.
    pub recipes: Recipes,
    /// The recipes of other workstations.
    pub stations: Vec<StationRecipe>,
    /// The extra drops.
    pub loot: Loot,
    /// The menu.
    pub browser: Browser,
    /// The dialogs.
    pub dialogs: Dialogs,
    /// Whether players know every recipe.
    pub discover: bool,
    /// Whether outdated copies are brought up to date.
    pub auto_update: bool,
    /// The effects, only of items that have any.
    holders: Vec<Arc<Holder>>,
    /// The slots of those.
    slots: SlotSet,
    /// What the handlers are needed for.
    pub uses: Uses,
}

/// What the loaded items need handlers for.
#[derive(Clone, Copy, Default)]
pub struct Uses {
    /// Furnaces or campfires cook items.
    pub cooks: bool,
    /// A furnace recipe asks for its own fuel.
    pub fuels: bool,
    /// An item burns.
    pub burns: bool,
    /// A stonecutter or smithing table makes items.
    pub cuts: bool,
    /// An anvil makes or repairs items.
    pub anvils: bool,
    /// A brewing stand makes items.
    pub brews: bool,
    /// Who takes the result of a furnace or brewing stand needs a permission.
    pub gated: bool,
    /// An item has the material of a block.
    pub places: bool,
    /// An item may be shot.
    pub shoots: bool,
    /// An item stays at its last point of durability.
    pub keeps: bool,
}

/// Whether a handler has something to do.
type Needed = fn(&Loaded) -> bool;

/// A registered handler.
struct Handler {
    sub: Subscription,
    needed: Needed,
    switch: Switch,
}

/// The module.
pub struct Items {
    engine: Arc<Engine>,
    lang: Lang,
    loaded: RwLock<Arc<Loaded>>,
    /// What item strings find; ahead of `loaded` while a reload builds items on other items.
    stock: Arc<RwLock<Stock>>,
    handlers: Mutex<Vec<Handler>>,
    /// The keys of the recipes the server has from this module.
    registered: Mutex<Vec<String>>,
    /// The players with a crafting table open.
    tables: Mutex<FastSet<Id>>,
    /// The players whose anvil does not know yet how much material it takes.
    anvils: Mutex<FastSet<Id>>,
    /// The fuel burning in furnaces, if a recipe asks for it, and when it is burnt for sure.
    fires: Mutex<FastMap<(World, Spot), (Cell, Instant)>>,
    /// The dialogs players were shown last.
    dialogs: Mutex<FastMap<Id, Arc<Dialog>>>,
}

/// Gives item strings the items.
struct Provider(Arc<RwLock<Stock>>);

impl ItemProvider for Provider {
    fn build(&self, id: &str) -> Option<ItemStack> {
        read(&self.0).get(id).cloned()?.stack.try_clone().ok()
    }

    fn exists(&self, id: &str) -> bool {
        read(&self.0).contains_key(id)
    }
}

/// Gives the engine the effects of items.
struct Worn(Arc<Items>);

/// The module as the plugin knows it.
struct Installed(Arc<Items>);

impl Source for Worn {
    fn slots(&self) -> SlotSet {
        self.0.loaded().slots
    }

    fn item(&self, q: &Query<'_>, slot: Slot, stack: &ItemStack, out: &mut Vec<Active>) {
        let Some(id) = id_of(stack.handle()) else {
            return;
        };
        let loaded = self.0.loaded();
        let Some(item) = loaded.stock.get(id.as_str()) else {
            return;
        };
        // One that came in a way nothing else notices, such as a command of another plugin.
        if loaded.auto_update && is_old(stack, item) {
            let _ = self.0.update_later(q.player);
        }
        if item.slots.contains(slot) && !item.holder.is_empty() {
            out.push(Active { holder: Arc::clone(&item.holder), level: 1.0, slot });
        }
    }
}

/// Starts the module.
pub fn start(s: &mut Setup<'_>) -> Result<Arc<dyn Module>> {
    let items = Arc::new(Items {
        engine: Arc::clone(s.engine),
        lang: Lang::default(),
        loaded: RwLock::default(),
        stock: Arc::default(),
        handlers: Mutex::default(),
        registered: Mutex::default(),
        tables: Mutex::default(),
        anvils: Mutex::default(),
        fires: Mutex::default(),
        dialogs: Mutex::default(),
    });
    s.engine.items.register(NAMESPACE, Arc::new(Provider(Arc::clone(&items.stock))));
    s.engine.register_source(Arc::new(Worn(Arc::clone(&items))));
    let asked = Arc::clone(&items);
    s.engine.register_placeholders(NAMESPACE, move |player, params| asked.placeholder(player, params))?;
    commands::register(s, &items)?;
    handlers(s, &items)?;
    items.arm();
    s.offers.items = Some(Arc::clone(&items));
    Ok(Arc::new(Installed(items)))
}

impl Items {
    /// What is loaded now.
    #[must_use]
    pub fn loaded(&self) -> Arc<Loaded> {
        Arc::clone(&read(&self.loaded))
    }

    /// Rests the handlers nothing loaded needs.
    fn arm(&self) {
        let loaded = self.loaded();
        for handler in lock(&self.handlers).iter() {
            handler.switch.set(&handler.sub, (handler.needed)(&loaded));
        }
    }

    fn placeholder(&self, player: Option<Uuid>, params: &str) -> Option<String> {
        let loaded = self.loaded();
        if params == "count" {
            return Some(loaded.stock.len().to_string());
        }
        if let Some(id) = params.strip_prefix("exists_") {
            return Some(loaded.stock.contains_key(id).to_string());
        }
        if let Some(id) = params.strip_prefix("name_") {
            return loaded.stock.get(id).map(|i| i.name.clone());
        }
        if let Some(id) = params.strip_prefix("rarity_") {
            return loaded.stock.get(id).map(|i| i.rarity.as_deref().unwrap_or("").to_owned());
        }
        let id = params.strip_prefix("is_active_")?;
        let holder = &loaded.stock.get(id)?.holder;
        let state = self.engine.player(player?)?;
        Some(state.active().holders.iter().any(|a| a.holder.uid == holder.uid).to_string())
    }

    /// Replaces the recipes the server knows.
    fn register_recipes(&self, loaded: &Loaded, notes: &mut Vec<String>) {
        let mut keys = Vec::new();
        for old in std::mem::take(&mut *lock(&self.registered)) {
            let _ = raw::recipes::remove(&old);
        }
        // The server keeps the recipes of a plugin that was reloaded.
        for key in loaded.recipes.iter().map(|r| &r.key).chain(loaded.stations.iter().map(|r| &r.key)) {
            let _ = raw::recipes::remove(key);
        }
        let crafting = loaded.recipes.iter().map(|r| (&r.key, register::crafting(r)));
        let stations = loaded.stations.iter().map(|r| (&r.key, r.register()));
        for (key, result) in crafting.chain(stations) {
            match result {
                Ok(()) => keys.push(key.clone()),
                Err(e) => notes.push(format!("the recipe {key}: {e}")),
            }
        }
        *lock(&self.registered) = keys;
    }
}

/// The workstation of recipes that name none.
const CRAFTING: &str = "crafting_table";

impl Module for Installed {
    fn name(&self) -> &'static str {
        "items"
    }

    fn reload(&self, r: &mut Reload<'_, '_>) -> String {
        let items = &self.0;
        items.lang.reload(r.dir, "items", &mut r.compiler.notes);
        let config = files::load(r.dir, "items/config.yml", &mut r.compiler.notes);
        let found = files::definitions(r.dir, "items/rarities", &mut r.compiler.notes);
        let rarities = Rarities::load(config.get("rarity"), found, &mut r.compiler.notes);
        let defs = definitions(r.dir, &mut r.compiler.notes);
        let stock = definition::build(r, &defs, &rarities, |done| *write(&items.stock) = done);
        let (recipes, stations) = items.recipes(r, &defs, &stock);
        let loots = files::definitions(r.dir, "items/loots", &mut r.compiler.notes);
        let loot = Loot::load(r, &loots);
        let dialogs = dialog::load(files::definitions(r.dir, "items/dialogs", &mut r.compiler.notes));
        let list: Vec<Arc<Item>> = stock.values().cloned().collect();
        let browser = Browser::new(config.get("items-gui"), &list, &mut r.compiler.notes);
        let acting = || list.iter().filter(|i| !i.holder.is_empty());
        let loaded = Loaded {
            uses: uses(&stock, &stations),
            holders: acting().map(|i| Arc::clone(&i.holder)).collect(),
            slots: acting().fold(SlotSet::default(), |s, i| s.union(i.slots)),
            stock,
            recipes,
            stations,
            loot,
            browser,
            dialogs,
            discover: config.bool_or("discover-recipes", true),
            auto_update: config.bool_or("auto-update-items", true),
        };
        items.register_recipes(&loaded, &mut r.compiler.notes);
        let summary = format!(
            "{} items, {} rarities, {} loots, {} dialogs",
            loaded.stock.len(),
            rarities.count(),
            loaded.loot.count,
            loaded.dialogs.len()
        );
        *write(&items.loaded) = Arc::new(loaded);
        items.arm();
        if items.engine.is_running() {
            items.refresh_players();
        }
        summary
    }

    fn holders(&self) -> Vec<Arc<Holder>> {
        self.0.loaded().holders.clone()
    }

    fn disable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        for key in std::mem::take(&mut *lock(&self.0.registered)) {
            let _ = raw::recipes::remove(&key);
        }
        Ok(())
    }
}

impl Items {
    /// After a reload: updates what players carry and shows them new recipes.
    fn refresh_players(self: &Arc<Self>) {
        for state in self.engine.players() {
            let (items, player) = (Arc::clone(self), state.uuid);
            // The server takes over the new recipes with its next tick.
            let sent = scheduler::run_on(Owner::of_entity(player), 1, move |ctx| {
                items.update_inventory(ctx, player)?;
                crafting::discover(ctx, player, &items.loaded())
            });
            if let Err(e) = sent {
                failed("updating items", &e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::load::recipe_of;
    use super::*;

    fn read(text: &str) -> Option<(String, Node)> {
        recipe_of(&Node::parse(text).unwrap())
    }

    #[test]
    fn finds_recipes_of_both_forms() {
        let (kind, node) = read("item:\n  recipes:\n    recipe: [stick]\n    give-amount: 2").unwrap();
        assert_eq!((kind.as_str(), node.i64_or("give-amount", 1)), (CRAFTING, 2));
        let (kind, _) = read("item:\n  recipes:\n    type: Furnace\n    input: stick").unwrap();
        assert_eq!(kind, "furnace");
        let old = "item:\n  recipe: ['', stick]\n  crafting-permission: a.b\n  recipe-give-amount: 3";
        let (kind, node) = read(old).unwrap();
        assert_eq!((kind.as_str(), node.i64_or("give-amount", 1)), (CRAFTING, 3));
        assert_eq!(permission(&node).as_deref(), Some("a.b"));
    }

    #[test]
    fn items_without_a_recipe() {
        assert!(read("item:\n  name: x").is_none());
        assert!(read("item:\n  recipe: ['', '']").is_none());
        assert!(read("item:\n  craftable: false\n  recipes:\n    recipe: [stick]").is_none());
    }
}
