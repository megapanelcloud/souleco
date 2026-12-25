//! The event handlers of the engine.
//!
//! Each handler is registered once and armed only while a loaded configuration needs it. It finds
//! the player, asks [`Engine::wants`] (one map lookup and one bit test) and only then builds a
//! trigger.

use std::sync::Arc;
use std::time::{Duration, Instant};

use soulshale_plugin::abi::events::{effect_action, effect_cause, fish_state, interact};
use soulshale_plugin::abi::{face, item_stack};
use soulshale_plugin::prelude::*;
use soulshale_plugin::{BlockState, Concurrent, ItemRef, Subscription, World, WorldHandle, event};

use crate::core::inv;
use crate::core::lookup::lent;
use crate::core::rest::Switch;
use crate::core::util::{self, FastMap, Spot, lock, some};
use crate::engine::holder::Passive;
use crate::engine::trigger::{Slot, SlotSet, Trigger, TriggerData, TriggerKind, TriggerMask};
use crate::engine::{Engine, PlayerState};

mod actions;
mod blocks;
mod delivered;
mod fight;
mod keep;

use actions::clicked;
use actions::enchanted;
use actions::fish;
use actions::item_damage;
use actions::moved;
use actions::potion_effect;
use actions::shoot_bow;
use actions::simple;
use actions::slot_changed;
use actions::with_victim;
use blocks::block_break;
use blocks::block_drop;
use blocks::entity_dies;
use blocks::entity_drops;
use blocks::face_step;
use delivered::{block_settled, entity_settled, item_spawns};
use fight::damage;
use keep::died;
use keep::return_items;

/// What a handler exists for.
#[derive(Clone, Copy, Debug, Default)]
struct Needs {
    triggers: TriggerMask,
    passives: u64,
    /// Changes of equipment slots matter.
    equipment: bool,
    /// Changes of inventory slots matter.
    inventory: bool,
    /// Placed blocks are remembered.
    placed: bool,
    always: bool,
}

/// A registered handler with what it exists for.
pub struct Handler {
    subscription: Subscription,
    switch: Switch,
    needs: Needs,
}

/// Arms the handlers something needs and rests all others.
pub(super) fn arm(handlers: &[Handler], used: TriggerMask, passives: u64, slots: SlotSet, placed: bool) {
    let mut armed = 0;
    for h in handlers {
        let n = &h.needs;
        let on = n.always
            || n.triggers & used != 0
            || n.passives & passives != 0
            || (n.equipment && slots.equipment != 0)
            || (n.inventory && slots.inventory != 0)
            || (n.placed && placed);
        armed += usize::from(on);
        h.switch.set(&h.subscription, on);
    }
    soulshale_plugin::debug!("{armed} of {} event handlers are in use", handlers.len());
}

const fn passive(kind: Passive) -> u64 {
    1 << kind as u8
}

fn on(kinds: &[TriggerKind]) -> Needs {
    Needs { triggers: kinds.iter().fold(0, |m, k| m | k.bit()), ..Needs::default() }
}

/// Brewing stands and who used them last.
#[derive(Default)]
struct Stands(std::sync::Mutex<FastMap<(World, Spot), Stand>>);

struct Stand {
    player: Uuid,
    at: Instant,
    ingredient: Option<ItemStack>,
}

impl Stands {
    /// Someone opened a stand.
    fn used(&self, world: WorldHandle, pos: BlockPos, player: Uuid) {
        let now = Instant::now();
        let place = (World(world), util::spot(pos));
        let mut stands = lock(&self.0);
        if stands.len() >= 512 {
            stands.retain(|_, s| now.duration_since(s.at) < Duration::from_secs(600));
        }
        let ingredient = stands.remove(&place).and_then(|s| s.ingredient);
        stands.insert(place, Stand { player, at: now, ingredient });
    }
}

/// What an enchanting table takes besides levels.
const LAPIS: &str = "minecraft:lapis_lazuli";

impl PlayerState {
    /// The body of a respawned player is new: nothing is applied to it yet.
    fn reborn(&self) {
        lock(&self.attributes).clear();
    }
}

/// Registers handlers with a common head: what each is needed for, its event with options and what
/// it does.
macro_rules! handlers {
    ($engine:ident, $load:ident, $out:ident; $( $needs:expr, $kind:ty $(, $option:ident($($arg:expr)?))* => |$e:ident, $n:ident, $ctx:ident| $body:expr; )*) => {
        $({
            let engine = Arc::clone($engine);
            let switch = Switch::default();
            let on = switch.clone();
            let subscription = $load.on::<$kind>()$(.$option($($arg)?))*.handle(move |_, $ctx, $e| {
                let $n = &engine;
                if !on.is_on() || !$n.is_running() {
                    return Ok(());
                }
                #[allow(unused_mut, reason = "only handlers that change the event need it")]
                let mut run = || -> Result<()> { $body };
                if let Err(e) = run() {
                    util::failed(stringify!($kind), &e);
                }
                Ok(())
            })?;
            $out.push(Handler { subscription, switch, needs: $needs });
        })*
    };
}

mod register;
pub use register::register;

#[cfg(test)]
mod tests {
    use super::actions::inventory_slot;
    use super::*;

    #[test]
    fn a_retracting_piston_pulls_back() {
        assert_eq!(face_step(face::EAST, true), (1, 0, 0));
        assert_eq!(face_step(face::EAST, false), (-1, 0, 0));
        assert_eq!(face_step(face::UP, false), (0, -1, 0));
    }

    #[test]
    fn menu_slots_become_inventory_slots() {
        assert_eq!(inventory_slot(36), Some(0));
        assert_eq!(inventory_slot(44), Some(8));
        assert_eq!(inventory_slot(9), Some(9));
        assert_eq!(inventory_slot(5), Some(39));
        assert_eq!(inventory_slot(8), Some(36));
        assert_eq!(inventory_slot(45), Some(40));
        assert_eq!(inventory_slot(0), None);
    }
}
