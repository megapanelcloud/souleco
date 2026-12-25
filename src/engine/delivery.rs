//! What a drop event leads to once its items are in the world.
//!
//! Soulshale (beta.39) shows every handler the drops as they were, not as an earlier handler left
//! them, and a new list takes the place of theirs. SoulEco therefore never writes that list: it
//! works on the item entities themselves a tick later, when every plugin has had its say.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use soulshale_plugin::prelude::*;
use soulshale_plugin::{ErrorCode, World, WorldHandle};

use crate::core::snbt;
use crate::core::util::{self, FastMap, Id, Spot, lock};
use crate::engine::Engine;
use crate::engine::collect::{self, Rooms};
use crate::engine::drops::DropOp;
use crate::engine::held::{self, Carried};
use crate::engine::kept::Kept;
use crate::engine::settle::{Back, Settled, settle};

/// The pickup delay of an item nothing picks up and nothing merges into.
const WAIT: i64 = 32767;
/// The pickup delay of a fresh drop.
const FRESH: i64 = 10;
/// Every event is followed by its delivery; this only bounds lists that are not.
const MOST: usize = 1024;

/// What drops: a broken block or a dead mob.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// A block of a world.
    Block(World, Spot),
    /// A mob.
    Mob(Id),
}

impl Source {
    /// A block.
    pub fn block(world: WorldHandle, pos: BlockPos) -> Source {
        Source::Block(World(world), util::spot(pos))
    }
}

/// Which of the drops a block or mob only held.
#[derive(Default)]
pub enum Held {
    /// None: all of it is loot.
    #[default]
    Nothing,
    /// All of it.
    All,
    /// What the mob carried.
    Carried(Carried),
}

impl Held {
    fn counts(&self, stacks: &[ItemStack]) -> Vec<u32> {
        match self {
            Held::Nothing => Vec::new(),
            Held::All => stacks.iter().map(|s| s.count().unwrap_or(0)).collect(),
            Held::Carried(carried) => held::counts(stacks, carried),
        }
    }
}

/// What SoulEco has in mind for the drops of one event.
#[derive(Default)]
pub struct Plan {
    /// Who broke or killed.
    pub player: Option<Uuid>,
    /// The changes of effects.
    pub ops: Vec<DropOp>,
    /// SoulEco's own loot.
    pub loot: Vec<ItemStack>,
    /// Whether everything goes to the player.
    pub collect: bool,
    /// Whether nothing drops after all.
    pub cancelled: bool,
    /// What the effects leave alone.
    pub held: Held,
}

impl Plan {
    /// Whether the item entities of the event are its business.
    pub fn touches_drops(&self) -> bool {
        !self.ops.is_empty() || self.collect || self.cancelled
    }

    /// Whether there is nothing to do.
    pub fn is_idle(&self) -> bool {
        !self.touches_drops() && self.loot.is_empty()
    }
}

/// An item entity and its pickup delay before SoulEco held it back.
pub type Waiting = (Uuid, i64);

/// A plan on its way, with where it happens.
pub struct Delivery {
    pub plan: Plan,
    pub world: WorldHandle,
    /// The middle of the block, or where the mob died.
    pub at: Vec3,
    pub items: Vec<Waiting>,
}

impl Delivery {
    /// Whether it happens exactly there.
    #[allow(clippy::float_cmp, reason = "the server spawns the drops at the very position of the mob")]
    fn is_at(&self, world: WorldHandle, at: Vec3) -> bool {
        World(self.world) == World(world) && self.at.x == at.x && self.at.y == at.y && self.at.z == at.z
    }
}

/// The plans between their event and their delivery.
#[derive(Default)]
pub struct Plans {
    /// Of events whose handlers still run.
    coming: Mutex<FastMap<Source, Plan>>,
    /// Of mobs whose items are still to appear.
    mobs: Mutex<Vec<(Id, Delivery)>>,
    waiting: AtomicUsize,
    /// Of blocks, until the tick after their event.
    pub blocks: Kept<Delivery>,
    /// Items that are still their collector's alone.
    pub owned: Kept<Vec<Uuid>>,
    /// The room of the players that items were sent to in this tick.
    pub rooms: Rooms,
}

impl Plans {
    /// Adds to the plan of a source.
    pub fn plan(&self, source: Source, add: impl FnOnce(&mut Plan)) {
        let mut coming = lock(&self.coming);
        if coming.len() >= MOST {
            coming.clear();
        }
        add(coming.entry(source).or_default());
    }

    /// Whether a source has a plan.
    pub fn has(&self, source: Source) -> bool {
        lock(&self.coming).contains_key(&source)
    }

    /// Ends the planning of a source.
    pub fn take(&self, source: Source) -> Option<Plan> {
        lock(&self.coming).remove(&source)
    }

    /// Keeps the delivery of a mob until its items have appeared. Mobs that die on the very
    /// same spot cannot be told apart, so nothing of theirs counts as loot.
    pub fn expect(&self, mob: Id, mut delivery: Delivery) {
        let mut mobs = lock(&self.mobs);
        if mobs.len() >= MOST {
            mobs.clear();
        }
        for (_, other) in mobs.iter_mut().filter(|(_, d)| d.is_at(delivery.world, delivery.at)) {
            other.plan.held = Held::All;
            delivery.plan.held = Held::All;
        }
        mobs.push((mob, delivery));
        self.waiting.store(mobs.len(), Ordering::Release);
    }

    /// Takes every delivery that still waits for its tick.
    pub fn rest(&self) -> Vec<Delivery> {
        let mut all = self.blocks.rest();
        let mobs = std::mem::take(&mut *lock(&self.mobs));
        self.waiting.store(0, Ordering::Release);
        all.extend(mobs.into_iter().map(|(_, delivery)| delivery));
        all
    }

    /// The mob that died right there and has business with its items.
    pub fn waits_at(&self, world: WorldHandle, at: Vec3) -> Option<Id> {
        if self.waiting.load(Ordering::Acquire) == 0 {
            return None;
        }
        lock(&self.mobs).iter().find(|(_, d)| d.plan.touches_drops() && d.is_at(world, at)).map(|(id, _)| *id)
    }

    /// Adds an item to the delivery of a mob.
    pub fn appeared(&self, mob: Id, item: Waiting) {
        if let Some((_, delivery)) = lock(&self.mobs).iter_mut().find(|(id, _)| *id == mob) {
            delivery.items.push(item);
        }
    }

    /// The delivery of a mob, with the items that appeared.
    pub fn collect(&self, mob: Id) -> Option<Delivery> {
        let mut mobs = lock(&self.mobs);
        let index = mobs.iter().position(|(id, _)| *id == mob)?;
        let (_, delivery) = mobs.remove(index);
        self.waiting.store(mobs.len(), Ordering::Release);
        Some(delivery)
    }
}

/// Keeps an item entity where it is until the delivery: nothing picks it up or merges with it.
pub fn hold(ctx: &Ctx<'_>, item: Uuid) -> Waiting {
    let entity = ctx.entity(item);
    let delay = entity
        .nbt()
        .ok()
        .and_then(|text| snbt::parse(&text))
        .and_then(|nbt| nbt.get("PickupDelay").text())
        .and_then(|text| text.parse().ok())
        .unwrap_or(FRESH);
    release(ctx, item, WAIT);
    (item, delay)
}

/// Lets an item be picked up again after `delay` ticks.
pub fn release(ctx: &Ctx<'_>, item: Uuid, delay: i64) {
    if let Err(e) = ctx.entity(item).merge_nbt(&format!("{{PickupDelay:{delay}s}}")) {
        util::failed("the pickup delay of a drop", &e);
    }
}

/// A new item entity, held back; `None` if the server or another plugin does not let it appear.
/// Its stack is then given to nobody: whoever said no may have handed it out.
fn spawn(ctx: &Ctx<'_>, world: WorldHandle, at: Vec3, stack: &ItemStack) -> Option<Waiting> {
    let spawned = Key::of("minecraft:item").and_then(|item| {
        let nbt = format!("{{Item:{},PickupDelay:{WAIT}s}}", stack.to_snbt()?);
        ctx.world(world).spawn(item, at, 0.0, 0.0, &nbt)
    });
    match spawned {
        Ok(entity) => Some((entity, FRESH)),
        Err(e) => {
            util::failed("a drop that does not appear", &e);
            None
        }
    }
}

/// Does what was planned with what is there. An item another plugin took or removed stays gone.
/// A step that fails leaves its item as it is; the others still get theirs.
pub fn deliver(engine: &Arc<Engine>, ctx: &Ctx<'_>, delivery: Delivery, stopping: bool) {
    let Delivery { plan, world, at, mut items } = delivery;
    if plan.cancelled {
        for (item, _) in items {
            if let Err(e) = ctx.entity(item).remove() {
                util::failed("a drop that was cancelled", &e);
            }
        }
        return;
    }
    let mut stacks = Vec::new();
    items.retain(|&(item, delay)| match ctx.entity(item).slot("contents") {
        Ok(stack) if !stack.is_empty() => {
            stacks.push(stack);
            true
        }
        Ok(_) => false,
        Err(e) => {
            if e.code() != ErrorCode::NotFound {
                util::failed("a drop that cannot be read", &e);
                release(ctx, item, delay);
            }
            false
        }
    });
    // Without an effect on them the stacks stay as they are and need no copies.
    let changed = (!plan.ops.is_empty()).then(|| {
        let held = plan.held.counts(&stacks);
        settle(&stacks, &held, |loot| plan.ops.iter().try_for_each(|op| op.apply(engine, loot).map(|_| ())))
    });
    let settled =
        changed.and_then(|settled| settled.map_err(|e| util::failed("the effects on drops", &e)).ok());
    let settled = settled
        .unwrap_or_else(|| Settled { back: stacks.iter().map(|_| Back::Keep).collect(), extra: Vec::new() });
    // Each item entity with what lies in it.
    let mut all = Vec::with_capacity(items.len());
    let mut split = Vec::new();
    for (((item, delay), stack), back) in items.into_iter().zip(stacks).zip(settled.back) {
        let (new, moved) = match back {
            Back::Keep => (None, None),
            Back::Set(new) => (Some(new), None),
            Back::Split(new, moved) => (Some(new), Some(moved)),
            Back::Remove => {
                if let Err(e) = ctx.entity(item).remove() {
                    util::failed("a drop an effect could not remove", &e);
                    release(ctx, item, delay);
                }
                continue;
            }
        };
        let stack = match new.map(|new| ctx.entity(item).set_slot("contents", &new).map(|()| new)) {
            None => stack,
            Some(Ok(new)) => {
                split.extend(moved);
                new
            }
            // What was to move away is still in it.
            Some(Err(e)) => {
                util::failed("a drop an effect could not change", &e);
                stack
            }
        };
        all.push(((item, delay), stack));
    }
    let new = split.into_iter().chain(settled.extra).chain(plan.loot);
    all.extend(new.filter_map(|stack| spawn(ctx, world, at, &stack).map(|item| (item, stack))));
    match plan.player.filter(|_| plan.collect) {
        Some(player) => collect::to_player(engine, ctx, player, all, stopping),
        None => all.into_iter().for_each(|((item, delay), _)| release(ctx, item, delay)),
    }
}

/// Delivers everything that waits, for a plugin that stops: no later task will.
pub fn finish(engine: &Arc<Engine>, ctx: &Ctx<'_>) {
    for delivery in engine.plans.rest() {
        deliver(engine, ctx, delivery, true);
    }
    for items in engine.plans.owned.rest() {
        collect::free(ctx, &items);
    }
}
