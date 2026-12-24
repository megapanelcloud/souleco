//! Effects on blocks and drops.

use soulshale_plugin::prelude::*;
use soulshale_plugin::{BlockBox, BlockState, raw};

use crate::core::inv;
use crate::core::lookup::ItemSpec;
use crate::core::util::{self, FastSet, Spot};
use crate::engine::Engine;
use crate::engine::compile::{Args, Built};
use crate::engine::effects::breaking::break_all;
use crate::engine::effects::{Run, after_event, count, run, ticks};
use crate::engine::trigger::{Slot, Trigger, TriggerKind};

/// The most blocks a vein takes along.
const MAX_VEIN: u32 = 256;

/// How hard a block is to break; negative for never.
fn hardness(state: BlockState) -> f32 {
    raw::data::block_state_info(state.0).map_or(-1.0, |i| i.destroy_speed)
}

/// Which blocks around a mined one an effect takes along.
struct Along {
    check_hardness: bool,
    disable_on_sneak: bool,
    never: FastSet<Key>,
}

impl Along {
    fn parse(args: &mut Args<'_, '_>) -> Along {
        Along {
            check_hardness: args.bool("check_hardness", true),
            disable_on_sneak: args.bool("disable_on_sneak", false),
            never: args.keys("blacklisted_blocks", "minecraft:block"),
        }
    }

    /// Whether the effect works now at all; `None` if not, else the hardness that counts.
    fn start(&self, t: &Trigger<'_>) -> Result<Option<(BlockPos, f32)>> {
        let Some(block) = t.data.block.filter(|_| !t.data.synthetic) else {
            return Ok(None);
        };
        if self.disable_on_sneak && t.player().sneaking()? {
            return Ok(None);
        }
        Ok(Some((block.pos, hardness(block.state))))
    }

    fn takes(&self, t: &Trigger<'_>, state: BlockState, limit: f32) -> bool {
        let Ok(kind) = state.kind() else {
            return false;
        };
        if t.engine.keys.is_air(kind) || t.engine.keys.water == kind || self.never.contains(&kind) {
            return false;
        }
        let hard = hardness(state);
        hard >= 0.0 && (!self.check_hardness || hard <= limit)
    }
}

/// The 26 blocks around one.
fn around(pos: BlockPos) -> impl Iterator<Item = BlockPos> {
    (-1..=1).flat_map(move |x| {
        (-1..=1).flat_map(move |y| {
            (-1..=1).filter_map(move |z| {
                (x != 0 || y != 0 || z != 0).then_some(BlockPos { x: pos.x + x, y: pos.y + y, z: pos.z + z })
            })
        })
    })
}

/// Seeds by crop, for replanting.
fn seeds(crop: &str) -> Option<&'static str> {
    Some(match crop {
        "minecraft:wheat" => "minecraft:wheat_seeds",
        "minecraft:beetroots" => "minecraft:beetroot_seeds",
        "minecraft:carrots" => "minecraft:carrot",
        "minecraft:potatoes" => "minecraft:potato",
        "minecraft:nether_wart" => "minecraft:nether_wart",
        "minecraft:cocoa" => "minecraft:cocoa_beans",
        _ => return None,
    })
}

/// Takes one item of a kind out of the inventory.
fn take_one(ctx: &Ctx<'_>, player: Uuid, kind: Key) -> Result<bool> {
    for (slot, stack) in (0..).map(Slot::Inventory).zip(inv::all(ctx, player, 36)?) {
        if !stack.is_empty() && stack.kind()? == kind {
            let left = stack.count()?.saturating_sub(1);
            if left == 0 {
                inv::clear(ctx, player, slot)?;
            } else {
                stack.set_count(left)?;
                inv::set(ctx, player, slot, &stack)?;
            }
            return Ok(true);
        }
    }
    Ok(false)
}

/// Takes one item of a kind from what lies at a block: fresh drops cannot be picked up yet.
fn take_dropped(ctx: &Ctx<'_>, world: WorldHandle, pos: BlockPos, kind: Key) -> Result<bool> {
    let near = ctx.world(world).entities_near(util::center(pos), 2.0, Key::of("minecraft:item")?)?;
    for entity in near.into_iter().map(|uuid| ctx.entity(uuid)) {
        let stack = entity.slot("contents")?;
        if stack.is_empty() || stack.kind()? != kind {
            continue;
        }
        let left = stack.count()?.saturating_sub(1);
        if left == 0 {
            entity.remove()?;
        } else {
            stack.set_count(left)?;
            entity.set_slot("contents", &stack)?;
        }
        return Ok(true);
    }
    Ok(false)
}

fn replant(engine: &Engine) {
    engine.register_effect("replant_crops", |args| {
        let consume = args.bool("consume_seeds", false);
        let only_grown = args.bool("only_fully_grown", true);
        let effect = Run(move |t: &mut Trigger<'_>| {
            let Some(block) = t.data.block else {
                return Ok(false);
            };
            let kind = block.state.kind()?;
            let Some(max_age) = t.engine.keys.max_age(kind) else {
                return Ok(false);
            };
            let age = block.state.property("age")?.and_then(|a| a.parse::<u8>().ok());
            if only_grown && age != Some(max_age) {
                return Ok(false);
            }
            let Some(seeds) = seeds(&kind.name()?) else {
                return Ok(false);
            };
            let (seeds, young) = (Key::of(seeds)?, block.state.with_property("age", "0")?);
            let (player, world, pos) = (t.data.player, t.data.world, block.pos);
            after_event(t, player, 2, move |_, ctx| {
                let at = ctx.world(world);
                let free = at.block(pos)?.kind()? == Key::of("minecraft:air")?;
                if free
                    && raw::blocks::can_survive(ctx, world, pos, young.0)?
                    && (!consume || take_dropped(ctx, world, pos, seeds)? || take_one(ctx, player, seeds)?)
                {
                    at.set_block(pos, young)?;
                }
                Ok(())
            })
        });
        Some(Built::Triggered(TriggerKind::MineBlock.bit(), Box::new(effect)))
    });
}

fn drops(engine: &Engine) {
    collecting(engine);
    loot(engine);
}

/// Where drops go and what they become.
fn collecting(engine: &Engine) {
    // Straight into the inventory; what does not fit lands at the player's feet.
    engine.register_effect("telekinesis", |_| {
        let on = TriggerKind::BlockItemDrop.bit() | TriggerKind::EntityItemDrop.bit();
        let effect = Run(|t: &mut Trigger<'_>| {
            let player = t.ctx.player(t.data.player);
            let loot = std::mem::take(&mut t.out.drops);
            for stack in loot.into_iter().chain(std::mem::take(&mut t.out.held)) {
                if !stack.is_empty() {
                    player.give(&stack)?;
                }
            }
            t.out.drops_changed = true;
            let xp = util::round_random(t.out.xp);
            if xp > 0 {
                t.out.xp = 0.0;
                super::player::give_xp(t.ctx, t.data.player, xp)?;
            }
            Ok(true)
        });
        Some(Built::Triggered(on, Box::new(effect)))
    });
    engine.register_effect("autosmelt", |args| {
        let drop_xp = args.bool("drop_xp", true);
        run(move |t| {
            let mut any = false;
            let mut drops = std::mem::take(&mut t.out.drops);
            for stack in &mut drops {
                let Some(smelted) = t.engine.smelted(stack.kind()?) else {
                    continue;
                };
                let count = stack.count()?;
                *stack = ItemStack::new(smelted.item, count * smelted.count.max(1))?;
                if drop_xp {
                    t.out.xp += f64::from(smelted.xp) * f64::from(count);
                }
                any = true;
            }
            t.out.drops = drops;
            t.out.drops_changed |= any;
            Ok(any)
        })
    });
}

/// More drops.
fn loot(engine: &Engine) {
    engine.register_effect("multiply_drops", |args| {
        let fortune = args.has("fortune").then(|| args.num("fortune", 0.0));
        let multiplier = args.num("multiplier", if fortune.is_some() { 1.0 } else { 2.0 });
        let node = args.node("on_items");
        let only = args.compiler.items(args.at, node);
        run(move |t| {
            let factor = multiplier.eval(t).clamp(0.0, 64.0);
            let level = fortune.as_ref().map_or(0, |f| ticks(f.eval(t)).clamp(0, 255));
            let mut any = false;
            let mut extra = Vec::new();
            for stack in &t.out.drops {
                if stack.is_empty() || !(only.is_empty() || only.matches(stack.handle())) {
                    continue;
                }
                let count = f64::from(stack.count()?);
                // As the fortune enchantment does it: 0 to level + 1, of which the lowest two
                // mean no bonus.
                let bonus = if level > 0 {
                    let roll = util::random_index(usize::try_from(level).unwrap_or(0) + 2);
                    1 + i32::try_from(roll).unwrap_or(1).saturating_sub(1).max(0)
                } else {
                    1
                };
                let total = util::round_random(count * factor * f64::from(bonus)).clamp(0, 6400);
                any |= total != util::round_random(count);
                let mut left = u32::try_from(total).unwrap_or(0);
                stack.set_count(left.min(64))?;
                left = left.saturating_sub(64);
                while left > 0 {
                    let more = stack.try_clone()?;
                    more.set_count(left.min(64))?;
                    left = left.saturating_sub(64);
                    extra.push(more);
                }
            }
            t.out.drops_changed |= any;
            t.out.drops.append(&mut extra);
            Ok(any)
        })
    });
    engine.register_effect("drop_random_item", |args| {
        let mut items = Vec::new();
        for text in args.node("items").strings() {
            match ItemSpec::parse(&text) {
                Ok(spec) => items.push(spec),
                Err(e) => args.note(e),
            }
        }
        if items.is_empty() {
            args.note("`items` has no item");
            return None;
        }
        run(move |t| {
            let Some(stack) =
                items.get(util::random_index(items.len())).and_then(|i| i.build(&t.engine.items))
            else {
                return Ok(false);
            };
            // Together with the drops of the event, or on the ground.
            if matches!(t.data.kind, TriggerKind::BlockItemDrop | TriggerKind::EntityItemDrop) {
                t.out.drops.push(stack);
                t.out.drops_changed = true;
                return Ok(true);
            }
            let nbt = format!("{{Item:{},PickupDelay:10s}}", stack.to_snbt()?);
            let at = t.location()?;
            t.ctx.world(t.data.world).spawn(Key::of("minecraft:item")?, at, 0.0, 0.0, &nbt)?;
            Ok(true)
        })
    });
}

/// Everything around a mined block and behind it.
fn areas(engine: &Engine) {
    engine.register_effect("mine_radius", |args| {
        let radius = args.need_num("radius")?;
        let rules = Along::parse(args);
        run(move |t| {
            let Some((center, hard)) = rules.start(t)? else {
                return Ok(false);
            };
            let r = ticks(radius.eval(t)).clamp(0, 5);
            let world = t.ctx.world(t.data.world);
            let corner = |d: i32| BlockPos { x: center.x + d, y: center.y + d, z: center.z + d };
            let area = BlockBox { min: corner(-r), max: corner(r) };
            let mut found = Vec::new();
            for (pos, state) in util::positions(area.min, area.max).zip(world.blocks(area)?) {
                if util::spot(pos) != util::spot(center) && rules.takes(t, BlockState(state), hard) {
                    found.push(pos);
                }
            }
            break_all(t, found)
        })
    });
    // The blocks behind the mined one.
    engine.register_effect("drill", |args| {
        let amount = args.need_num("amount")?;
        let rules = Along::parse(args);
        run(move |t| {
            let Some((start, hard)) = rules.start(t)? else {
                return Ok(false);
            };
            let at = t.player().location()?;
            let look = util::direction(at.yaw, at.pitch);
            let (ax, ay, az) = (look.x.abs(), look.y.abs(), look.z.abs());
            let step = |v: f64| if v < 0.0 { -1 } else { 1 };
            let (x, y, z) = if ay >= ax && ay >= az {
                (0, step(look.y), 0)
            } else if ax >= az {
                (step(look.x), 0, 0)
            } else {
                (0, 0, step(look.z))
            };
            let world = t.ctx.world(t.data.world);
            let mut found = Vec::new();
            for i in 1..=ticks(amount.eval(t)).clamp(0, 32) {
                let pos = BlockPos { x: start.x + x * i, y: start.y + y * i, z: start.z + z * i };
                if !rules.takes(t, world.block(pos)?, hard) {
                    break;
                }
                found.push(pos);
            }
            break_all(t, found)
        })
    });
}

/// Registers this group.
pub fn register(engine: &Engine) {
    engine.register_effect("break_block", |_| {
        run(|t| match t.data.block {
            Some(block) if !t.data.synthetic && hardness(block.state) >= 0.0 => break_all(t, vec![block.pos]),
            _ => Ok(false),
        })
    });
    // Blocks of the same kind that touch each other.
    engine.register_effect("mine_vein", |args| {
        let limit = args.need_num("limit")?;
        let rules = Along { check_hardness: false, ..Along::parse(args) };
        run(move |t| {
            let Some((start, _)) = rules.start(t)? else {
                return Ok(false);
            };
            let Some(kind) = t.data.block.and_then(|b| b.state.kind().ok()) else {
                return Ok(false);
            };
            let limit = count(limit.eval(t), MAX_VEIN) as usize;
            let world = t.ctx.world(t.data.world);
            let mut seen: FastSet<Spot> = std::iter::once(util::spot(start)).collect();
            let mut found = Vec::new();
            let mut next = 0;
            let mut from = start;
            while found.len() < limit {
                for pos in around(from) {
                    if found.len() < limit
                        && seen.insert(util::spot(pos))
                        && world.block(pos).and_then(BlockState::kind).is_ok_and(|k| k == kind)
                    {
                        found.push(pos);
                    }
                }
                let Some(pos) = found.get(next) else {
                    break;
                };
                from = *pos;
                next += 1;
            }
            break_all(t, found)
        })
    });
    areas(engine);
    replant(engine);
    drops(engine);
}
