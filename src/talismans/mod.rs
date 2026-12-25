//! Talismans: items that work while they are carried, in the inventory, in shulker boxes, in the
//! ender chest or in the talisman bag.
//!
//! What runs when: a changed inventory slot is tested by its item type first; only a talisman's
//! type is looked at closer, and only a shulker box's content is read. The bag and the ender chest
//! are read on joining and when their menu changes. Nothing runs on a timer.

pub mod bag;
pub mod book;
pub mod carried;
mod commands;

use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use soulshale_plugin::Subscription;
use soulshale_plugin::abi::events::menu_flag;
use soulshale_plugin::prelude::*;

use crate::core::lang::Lang;
use crate::core::recipes::Recipe;
use crate::core::rest::Switch;
use crate::core::util::{self, FastMap, FastSet, Id, id, lock, read, write};
use crate::core::yaml::Node;
use crate::core::{files, inv, lookup};
use crate::engine::holder::{Active, Holder};
use crate::engine::trigger::{Slot, SlotSet};
use crate::engine::{Engine, Query, Source};
use crate::module::{Module, Reload, Setup};
use crate::talismans::bag::Bag;
use crate::talismans::book::Book;

mod carriers;
mod source;
pub(crate) mod tools;

use carriers::numbered;

/// The namespace of talismans in item strings and marks.
pub const NAMESPACE: &str = "talismans";

/// How long the answers of permissions with numbers are kept.
const FRESH: Duration = Duration::from_secs(60);
/// The highest numbers looked for in `talismans.bagsize.<n>` and `talismans.limit.<n>`.
const MOST_SLOTS: u32 = 54;
const MOST_LIMIT: u32 = 100;
/// The slots of an ender chest.
const ENDER_SLOTS: u32 = 27;

/// `config.yml` without the parts for loading.
#[derive(Default)]
struct Settings {
    discover: bool,
    inventory: bool,
    enderchest: bool,
    offhand_only: bool,
    top_only: bool,
    /// 0 to ask for permissions.
    limit: usize,
    no_shulker_place: bool,
    bag: Bag,
}

/// What one configuration run loaded.
#[derive(Default)]
struct State {
    settings: Settings,
    book: Book,
    /// The types of shulker boxes, empty when they are not read.
    boxes: FastSet<Key>,
}

/// What is kept for an online player: numbers and short lists of ids.
#[derive(Clone, Default)]
struct Carrier {
    /// The bag's size without bought slots.
    base: u32,
    bought: u32,
    limit: usize,
    asked: Option<Instant>,
    /// The talismans in the bag and in the ender chest, each once.
    bag: Vec<Box<str>>,
    ender: Vec<Box<str>>,
    /// How many holders of the bag the engine was given last, in front of those of the ender
    /// chest.
    from_bag: usize,
}

/// The handlers that rest while the configuration does not need them.
struct Handlers {
    place: (Subscription, Switch),
    close: (Subscription, Switch),
    join: (Subscription, Switch),
    permissions: (Subscription, Switch),
}

/// The module.
pub struct Talismans {
    engine: Arc<Engine>,
    lang: Lang,
    state: RwLock<Arc<State>>,
    carriers: Mutex<FastMap<Id, Carrier>>,
    /// Recipes read but not registered yet.
    recipes: Mutex<Vec<Recipe>>,
    source: OnceLock<usize>,
    handlers: OnceLock<Handlers>,
}

struct Carried(Arc<Talismans>);
struct Items(Arc<Talismans>);

impl lookup::ItemProvider for Items {
    fn build(&self, id: &str) -> Option<ItemStack> {
        self.0.state().book.find(id)?.item.try_clone().ok()
    }
    fn exists(&self, id: &str) -> bool {
        self.0.state().book.find(id).is_some()
    }
}

/// Starts the module.
pub fn start(s: &mut Setup<'_>) -> Result<Arc<dyn Module>> {
    let me = Arc::new(Talismans {
        engine: Arc::clone(s.engine),
        lang: Lang::default(),
        state: RwLock::default(),
        carriers: Mutex::default(),
        recipes: Mutex::default(),
        source: OnceLock::new(),
        handlers: OnceLock::new(),
    });
    s.engine.items.register(NAMESPACE, Arc::new(Items(Arc::clone(&me))));
    let _ = me.source.set(s.engine.register_source(Arc::new(Carried(Arc::clone(&me)))));
    commands::register(s.load, &me)?;
    let asked = Arc::clone(&me);
    s.engine.register_placeholders(NAMESPACE, move |player, params| asked.placeholder(player?, params))?;
    let (a, b, c, d) = (Arc::clone(&me), Arc::clone(&me), Arc::clone(&me), Arc::clone(&me));
    let on: [Switch; 4] = Default::default();
    let [placing, closing, joining, changing] = on.clone();
    let place = s.load.on::<event::BlockPlace>().priority(Priority::LOW).ignore_cancelled().handle(
        move |_, _, e| {
            if placing.is_on() && a.keeps(e.item().handle()) {
                e.cancel();
            }
            Ok(())
        },
    )?;
    // Nested: a menu of our own that opens closes the chest, too.
    let close = s.load.on::<event::InventoryClose>().nested().handle(move |_, ctx, e| {
        let chest = closing.is_on()
            && e.flags() & (menu_flag::PLUGIN | menu_flag::PLAYER_LEFT) == 0
            && e.menu_type() == "minecraft:generic_9x3";
        if chest { b.chest_closed(ctx, e.player(), e.has_pos().then(|| e.pos())) } else { Ok(()) }
    })?;
    let join = s.load.on::<event::PlayerJoin>().handle(move |_, ctx, e| {
        if joining.is_on() {
            c.engine.recipes.discover(ctx, e.player(), NAMESPACE);
        }
        Ok(())
    })?;
    let permissions = s.load.on::<event::PermissionsChanged>().handle(move |_, _, e| {
        if changing.is_on() && (e.node().starts_with("talismans.") || e.node().ends_with('*')) {
            d.ask_soon(e.player())?;
        }
        Ok(())
    })?;
    let [placing, closing, joining, changing] = on;
    let handlers = Handlers {
        place: (place, placing),
        close: (close, closing),
        join: (join, joining),
        permissions: (permissions, changing),
    };
    let _ = me.handlers.set(handlers);
    me.arm();
    s.offers.talismans = Some(Arc::clone(&me));
    Ok(me)
}

impl Talismans {
    fn state(&self) -> Arc<State> {
        Arc::clone(&read(&self.state))
    }

    /// Rests the handlers the configuration has no use for.
    fn arm(&self) {
        let state = self.state();
        let Some(handlers) = self.handlers.get() else {
            return;
        };
        for ((sub, switch), on) in [
            (&handlers.place, !state.book.is_empty()),
            (&handlers.close, state.reads_ender_chest()),
            (&handlers.join, state.settings.discover && !state.book.is_empty()),
            (&handlers.permissions, state.asks_permissions()),
        ] {
            switch.set(sub, on);
        }
    }

    /// Whether an item must not be placed as a block.
    fn keeps(&self, item: soulshale_plugin::abi::ItemStack) -> bool {
        let state = self.state();
        let stack = lookup::lent(item);
        let Ok(kind) = stack.kind() else {
            return false;
        };
        if state.book.kinds.contains(&kind) {
            return carried::id(&stack).is_some();
        }
        // Boxes are looked at here even if talismans in them do not work.
        state.settings.no_shulker_place
            && kind.name().is_ok_and(|n| n.ends_with("shulker_box"))
            && !carried::inside(&stack).is_empty()
    }

    // What is kept about players.

    fn placeholder(&self, player: Uuid, params: &str) -> Option<String> {
        let working = || self.engine.player(player).map(|p| p.active());
        let state = self.state();
        match params {
            "bagsize" | "bag_slots" | "limit" => {
                let carriers = lock(&self.carriers);
                let carrier = carriers.get(&id(player))?;
                Some(match params {
                    "bagsize" => bag::total(carrier.base, carrier.bought).to_string(),
                    "bag_slots" => carrier.bought.to_string(),
                    _ if state.settings.limit > 0 => state.settings.limit.to_string(),
                    _ => carrier.limit.to_string(),
                })
            }
            "active" => {
                let set = working()?;
                let count =
                    set.holders.iter().filter(|a| state.book.of_holder(a.holder.uid).is_some()).count();
                Some(count.to_string())
            }
            _ => {
                let uid = state.book.find(params.strip_prefix("has_")?)?.holder.uid;
                let has = working()?.holders.iter().any(|a| a.holder.uid == uid);
                Some(u8::from(has).to_string())
            }
        }
    }
}

fn ask_limit(player: Uuid) -> usize {
    numbered(player, "talismans.limit", MOST_LIMIT).unwrap_or(bag::UNLIMITED) as usize
}

impl Settings {
    fn read(node: &Node, r: &mut Reload<'_, '_>) -> Settings {
        let engine = r.compiler.engine;
        let mut notes = Vec::new();
        let bag = Bag::read(node.get("bag"), &engine.items, &mut |note| notes.push(note));
        for note in notes {
            r.compiler.note("talismans/config.yml", note);
        }
        Settings {
            discover: node.bool_or("crafting.discover", true),
            inventory: node.bool_or("read-inventory", true),
            enderchest: node.bool_or("read-enderchest", true),
            offhand_only: node.bool_or("offhand-only", false),
            top_only: node.bool_or("top-level-only", true),
            limit: usize::try_from(node.i64_or("talisman-limit", 54)).unwrap_or(0),
            no_shulker_place: node.bool_or("prevent-talisman-shulker-place", false),
            bag,
        }
    }
}

impl Module for Talismans {
    fn name(&self) -> &'static str {
        NAMESPACE
    }

    fn reload(&self, r: &mut Reload<'_, '_>) -> String {
        self.lang.reload(r.dir, NAMESPACE, &mut r.compiler.notes);
        let config = files::load(r.dir, "talismans/config.yml", &mut r.compiler.notes);
        let defs = files::definitions(r.dir, "talismans/talismans", &mut r.compiler.notes);
        let (book, recipes) = Book::read(&defs, r);
        let settings = Settings::read(&config, r);
        let mut boxes = FastSet::default();
        if config.bool_or("read-shulkerboxes", true) {
            match lookup::tag_keys("minecraft:item", "shulker_boxes") {
                Ok(keys) => boxes.extend(keys),
                Err(e) => r.compiler.note("talismans/config.yml", e),
            }
        }
        let count = book.all().len();
        *lock(&self.recipes) = recipes;
        *write(&self.state) = Arc::new(State { settings, book, boxes });
        // Read again with the new settings when the engine asks next.
        lock(&self.carriers).clear();
        self.arm();
        format!("{count} talismans")
    }

    fn link(&self, notes: &mut Vec<String>) {
        let recipes = std::mem::take(&mut *lock(&self.recipes));
        let before = self.engine.recipes.ids(NAMESPACE).len();
        for (id, problem) in self.engine.recipes.replace(NAMESPACE, recipes, &self.engine.items) {
            notes.push(format!("talisman `{id}`, recipe: {problem}"));
        }
        if self.state().settings.discover && self.engine.recipes.ids(NAMESPACE).len() > before {
            // New recipes are there a moment later. Those who join get them then.
            for player in Player::online().unwrap_or_default() {
                let (engine, player) = (Arc::clone(&self.engine), player.uuid());
                let _ = scheduler::run_on(Owner::of_entity(player), 40, move |ctx| {
                    engine.recipes.discover(ctx, player, NAMESPACE);
                    Ok(())
                });
            }
        }
    }

    fn holders(&self) -> Vec<Arc<Holder>> {
        self.state().book.all().iter().map(|t| Arc::clone(&t.holder)).collect()
    }
}

/// Tells the console about a task that failed.
fn report(what: &str, result: Result<()>) {
    if let Err(e) = result {
        util::failed(what, &e);
    }
}
