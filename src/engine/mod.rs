//! The effects engine all modules share.
//!
//! * A [`Source`] tells which [`Holder`]s a player has: enchantments on the equipment, talismans
//!   in the inventory, stats, custom items, actions.
//! * The engine keeps an indexed [`ActiveSet`] per player. It is rebuilt only when the server
//!   reports a change (equipment, inventory slot, world, skill level), never on a timer.
//! * An event looks its player up, tests one bit and is done when no effect wants the trigger.
//!   Handlers no loaded configuration needs are at rest and cost the server nothing.
//!
//! Handlers run on the owner of the player's world, several worlds at once. Per-player state is
//! behind small locks that are never held over a call into the server.

pub mod attributes;
pub mod chains;
pub mod collect;
pub mod compile;
pub mod conditions;
pub mod delivery;
pub mod drops;
pub mod effects;
pub mod events;
pub mod filters;
pub mod held;
pub mod holder;
pub mod kept;
pub mod placed;
pub mod room;
pub mod settle;
pub mod trigger;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use soulshale_plugin::prelude::*;
use soulshale_plugin::scheduler::TaskId;
use soulshale_plugin::services;

use crate::core::expr::Num;
use crate::core::gui::Menus;
use crate::core::inv;
use crate::core::lent::{Smelted, smelting_recipes};
use crate::core::lookup::{CustomItems, lent};
use crate::core::recipes::Recipes;
use crate::core::util::{self, FastMap, Id, Spot, lock, read, write};
use crate::core::{text, yaml::Node};
use crate::engine::attributes::Totals;
use crate::engine::compile::{BuildCondition, BuildEffect};
use crate::engine::holder::{Active, ActiveSet, Block, Body, Holder, Mutator, Passive, Test, same};
use crate::engine::trigger::{Slot, SlotSet, Trigger, TriggerData, TriggerKind, TriggerMask};

mod lifecycle;
mod passives;
mod run;
mod state;
mod timers;

pub use run::passes;

mod registry;

/// Tells which holders a player has.
pub trait Source: Send + Sync {
    /// The slots whose items matter.
    fn slots(&self) -> SlotSet {
        SlotSet::default()
    }

    /// The holders an item in a slot gives. Called when that slot changed, and only for stacks
    /// with components of their own (enchanted, named, custom): a plain item gives nothing.
    fn item(&self, _q: &Query<'_>, _slot: Slot, _stack: &ItemStack, _out: &mut Vec<Active>) {}

    /// The holders that come from no slot. Called on joining and [`Engine::refresh`].
    fn other(&self, _q: &Query<'_>, _out: &mut Vec<Active>) {}

    /// Decides which of the holders found work together (limits, only the best of a line).
    fn merge(&self, _player: Uuid, found: &[Active], out: &mut Vec<Active>) {
        out.extend_from_slice(found);
    }

    /// Holders that depend on those of all other sources (stats raised by items). Called after
    /// the others on every rebuild.
    fn derived(&self, _q: &Query<'_>, _others: &ActiveSet, _out: &mut Vec<Active>) {}

    /// A player left: forget what is kept about them.
    fn left(&self, _player: Uuid) {}
}

/// What a [`Source`] may read while it is asked.
pub struct Query<'a> {
    /// The engine.
    pub engine: &'a Arc<Engine>,
    /// The context of the player's owner.
    pub ctx: &'a Ctx<'a>,
    /// The player.
    pub player: Uuid,
}

struct Temporary {
    active: Active,
    until: Instant,
}

/// The engine's state of one online player.
pub struct PlayerState {
    /// The player.
    pub uuid: Uuid,
    /// What each source found, in the order of the sources.
    found: Mutex<Vec<Vec<Active>>>,
    temporary: Mutex<Vec<Temporary>>,
    /// When the timer for the end of temporary holders runs, if it does.
    ending: Mutex<Option<Instant>>,
    active: RwLock<Arc<ActiveSet>>,
    /// When a block may run again, by holder and block.
    cooldowns: Mutex<FastMap<u64, Instant>>,
    counters: Mutex<FastMap<u64, u32>>,
    attributes: Mutex<Totals>,
    tasks: Mutex<Vec<(u32, TaskId)>>,
    polling: Mutex<Option<TaskId>>,
    /// Blocks the plugin breaks for the player, so their events are known as such.
    breaking: Mutex<Vec<(Spot, Instant)>>,
    /// The distance moved that no trigger reported yet.
    moved: Mutex<f64>,
    /// The last right click, to count the two or three reports of one click once.
    clicked: Mutex<Option<Instant>>,
    /// The damage of the last hit before effects made it smaller, as bits; 0 if they did not.
    softened: AtomicU32,
    /// The last tridents in the air with what was active when they left the hand.
    thrown: Mutex<VecDeque<(util::Id, Arc<ActiveSet>)>>,
}

impl PlayerState {}

/// Keeps what effects can cost (magic): arguments like `mana_cost: 10`.
pub trait Purse: Send + Sync {
    /// Takes an amount of a currency from a player, or does nothing and answers no if they have
    /// less. With `only_ask` nothing is taken.
    fn pay(&self, player: Uuid, currency: u32, amount: f64, only_ask: bool) -> bool;
}

type Numbers = Arc<dyn Fn(Uuid, &str) -> Option<f64> + Send + Sync>;
type Placeholders = Arc<dyn Fn(Option<Uuid>, &str) -> Option<String> + Send + Sync>;

/// Texts and switches of the engine from `config.yml`.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// The message for a running cooldown; `%seconds%`. Empty for none.
    pub cooldown_message: String,
    /// Whether it goes to the action bar instead of the chat.
    pub cooldown_action_bar: bool,
}

/// The effects engine.
pub struct Engine {
    /// Registry keys used by filters.
    pub keys: filters::Keys,
    /// Custom items of all modules.
    pub items: CustomItems,
    /// Open menus.
    pub menus: Arc<Menus>,
    /// Crafting recipes of all modules.
    pub recipes: Arc<Recipes>,
    /// Blocks placed by players.
    pub placed: placed::Placed,
    /// What dying mobs carried.
    pub dying: held::Dying,
    /// What waits for the drops of an event.
    pub plans: delivery::Plans,
    settings: RwLock<Arc<Settings>>,
    attributes: attributes::Keys,
    effects: RwLock<FastMap<String, BuildEffect>>,
    conditions: RwLock<FastMap<String, BuildCondition>>,
    purse: OnceLock<Arc<dyn Purse>>,
    sources: RwLock<Vec<Arc<dyn Source>>>,
    players: RwLock<FastMap<Id, Arc<PlayerState>>>,
    placeholders: RwLock<Vec<(String, Placeholders)>>,
    /// Placeholders that are numbers, for expressions.
    numbers: RwLock<Vec<(String, Numbers)>>,
    names: RwLock<Vec<String>>,
    chains: RwLock<FastMap<String, Arc<[Block]>>>,
    /// The modules that are switched off.
    off: RwLock<Vec<&'static str>>,
    smelting: OnceLock<FastMap<Key, Smelted>>,
    /// The triggers any loaded configuration uses.
    used: AtomicU64,
    /// Whether any loaded configuration uses permanent effects of a kind, one bit each.
    used_passives: AtomicU64,
    /// The triggers and permanent effects of holders that effects give for a time: they are
    /// inside effects, where [`arm`](Self::arm) cannot see them.
    nested: Mutex<Vec<(TriggerMask, u64)>>,
    handlers: Mutex<Vec<events::Handler>>,
    running: AtomicBool,
}

/// Where the health of a player who left with a health bonus is kept.
const HEALTH_KEY: &str = "souleco:health";
/// The health no bonus is needed for.
const ORDINARY_HEALTH: f64 = 20.0;

impl Engine {
    /// A new engine with the built-in effects. Needs the server's registries (`load` or later).
    pub fn new() -> Result<Arc<Engine>> {
        let engine = Engine {
            keys: filters::Keys::resolve()?,
            items: CustomItems::default(),
            menus: Arc::default(),
            recipes: Arc::default(),
            placed: placed::Placed::default(),
            dying: held::Dying::new()?,
            plans: delivery::Plans::default(),
            settings: RwLock::default(),
            attributes: attributes::Keys::resolve(),
            effects: RwLock::default(),
            conditions: RwLock::default(),
            purse: OnceLock::new(),
            sources: RwLock::default(),
            players: RwLock::default(),
            placeholders: RwLock::default(),
            numbers: RwLock::default(),
            names: RwLock::new(vec![String::new()]),
            chains: RwLock::default(),
            off: RwLock::default(),
            smelting: OnceLock::new(),
            used: AtomicU64::new(0),
            used_passives: AtomicU64::new(0),
            nested: Mutex::default(),
            handlers: Mutex::default(),
            running: AtomicBool::new(false),
        };
        effects::register(&engine);
        Ok(Arc::new(engine))
    }

    // Registration.

    // Players.

    /// The state of an online player.
    #[must_use]
    pub fn player(&self, player: Uuid) -> Option<Arc<PlayerState>> {
        read(&self.players).get(&util::id(player)).cloned()
    }

    /// Every online player's state.
    #[must_use]
    pub fn players(&self) -> Vec<Arc<PlayerState>> {
        read(&self.players).values().cloned().collect()
    }

    /// The active set of a player if any effect wants one of the triggers.
    #[must_use]
    pub fn wants(&self, player: Uuid, triggers: TriggerMask) -> Option<Arc<ActiveSet>> {
        let players = read(&self.players);
        let set = read(&players.get(&util::id(player))?.active);
        (set.mask & triggers != 0).then(|| Arc::clone(&set))
    }

    /// [`Engine::wants`] for a hit of a projectile: for a trident counts what was active when the
    /// player threw it, because it is not in the hand any more.
    #[must_use]
    pub fn wants_of(&self, player: Uuid, projectile: Uuid, triggers: TriggerMask) -> Option<Arc<ActiveSet>> {
        match self.player(player)?.thrown(projectile) {
            Some(set) => (set.mask & triggers != 0).then_some(set),
            None => self.wants(player, triggers),
        }
    }

    // Permanent effects.

    // Running effects.

    /// Whether the engine reacts to events (between `enable` and `disable`).
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// Starts or stops reacting.
    pub fn set_running(&self, running: bool) {
        self.running.store(running, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_the_last_tridents() {
        let player = PlayerState::new(Uuid::from_u128(1), 0);
        let uuid = |n: u32| Uuid::from_u128(u128::from(n));
        for n in 1..=5 {
            let mut set = ActiveSet::default();
            set.mask = u64::from(n);
            player.throws(uuid(n), Arc::new(set));
        }
        assert!(player.thrown(uuid(1)).is_none(), "only a few are kept");
        assert_eq!(player.thrown(uuid(2)).map(|s| s.mask), Some(2));
        assert_eq!(player.thrown(uuid(5)).map(|s| s.mask), Some(5));
    }
}
