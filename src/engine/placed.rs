//! Remembers which blocks players placed, for the `player_placed` filter.
//!
//! Only blocks some filter asks about are remembered (ores, logs, crops, ...), one bit per block in
//! the data of their chunk, a key per chunk section. So nothing is kept in memory, the marks are
//! saved with the world and no mark ever pushes out another.

mod plan;

use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

use soulshale_plugin::BlockState;
use soulshale_plugin::prelude::*;

use crate::core::util::{FastSet, Spot, lock, read, spot, write};
use plan::{Piece, offset};

const KEY: &str = "souleco:placed";

/// The blocks worth remembering when a player places them.
#[derive(Clone, Debug, Default)]
pub struct Tracked {
    /// Some filter asks about placed blocks without naming them.
    pub all: bool,
    pub blocks: FastSet<Key>,
}

impl Tracked {
    pub fn add(&mut self, other: Tracked) {
        self.all |= other.all;
        self.blocks.extend(other.blocks);
    }

    fn is_empty(&self) -> bool {
        !self.all && self.blocks.is_empty()
    }

    fn contains(&self, block: Key) -> bool {
        self.all || self.blocks.contains(&block)
    }
}

/// The marks of placed blocks.
#[derive(Default)]
pub struct Placed {
    tracked: RwLock<Tracked>,
    /// Marked blocks broken just now: their drops are still to come.
    broken: Mutex<Vec<(World, Spot, Instant)>>,
}

/// Whether the block at a position is marked.
fn marked(ctx: &Ctx<'_>, world: WorldHandle, pos: BlockPos) -> Result<bool> {
    let (section, word, bit) = plan::section_bit(pos);
    let data = ctx.world(world).chunk_data(pos.x >> 4, pos.z >> 4);
    let words = data.get_data::<Vec<i64>>(&format!("{KEY}/{section}"))?;
    Ok(words.is_some_and(|w| plan::bit(&w, word, bit)))
}

/// Marks a position or takes its mark away; writes only what changes.
fn mark(ctx: &Ctx<'_>, world: WorldHandle, pos: BlockPos, value: bool) -> Result<()> {
    let (section, word, bit) = plan::section_bit(pos);
    let data = ctx.world(world).chunk_data(pos.x >> 4, pos.z >> 4);
    let key = format!("{KEY}/{section}");
    let mut words = data.get_data::<Vec<i64>>(&key)?.unwrap_or_default();
    if !plan::set_bit(&mut words, word, bit, value) {
        return Ok(());
    }
    if words.iter().all(|w| *w == 0) {
        data.remove_data(&key)?;
    } else {
        data.put_data(&key, words)?;
    }
    Ok(())
}

impl Placed {
    /// Sets the blocks worth remembering.
    pub fn track(&self, tracked: Tracked) {
        *write(&self.tracked) = tracked;
    }

    /// Whether any block is remembered at all.
    #[must_use]
    pub fn is_used(&self) -> bool {
        !read(&self.tracked).is_empty()
    }

    /// A player placed a block. One that is not tracked clears what was left at its place.
    pub fn placed(&self, ctx: &Ctx<'_>, world: WorldHandle, pos: BlockPos, block: Key) -> Result<()> {
        if !self.is_used() {
            return Ok(());
        }
        let tracked = read(&self.tracked).contains(block);
        mark(ctx, world, pos, tracked)
    }

    /// A piston moves blocks: their marks move along.
    pub fn pushed(
        &self,
        ctx: &Ctx<'_>,
        world: WorldHandle,
        blocks: &[BlockPos],
        step: (i32, i32, i32),
    ) -> Result<()> {
        let before = blocks.iter().map(|&p| Ok((p, marked(ctx, world, p)?))).collect::<Result<Vec<_>>>()?;
        plan::moved(&before, step).into_iter().try_for_each(|(pos, value)| mark(ctx, world, pos, value))
    }

    /// A sticky piston that faces `facing` pulls without the server saying which blocks. Their
    /// marks are copied to where they may end up, and stay where they were in case they do not move.
    pub fn pulled(
        &self,
        ctx: &Ctx<'_>,
        world: WorldHandle,
        piston: BlockPos,
        facing: (i32, i32, i32),
    ) -> Result<()> {
        let head = offset(piston, facing);
        let step = (-facing.0, -facing.1, -facing.2);
        let (air, slime, honey) =
            (Key::of("minecraft:air")?, Key::of("minecraft:slime_block")?, Key::of("minecraft:honey_block")?);
        let blocks = plan::dragged(offset(head, facing), step, [piston, head], |pos| {
            let kind = ctx.world(world).block(pos).and_then(BlockState::kind)?;
            Ok::<_, Error>(match kind {
                k if k == air => Piece::Air,
                k if k == slime => Piece::Slime,
                k if k == honey => Piece::Honey,
                _ => Piece::Block,
            })
        })?;
        let mut targets = Vec::new();
        for pos in blocks {
            if marked(ctx, world, pos)? {
                targets.push(offset(pos, step));
            }
        }
        targets.into_iter().try_for_each(|pos| mark(ctx, world, pos, true))
    }

    /// A block broke: forgets its mark, but still answers for its drops.
    pub fn broken(&self, ctx: &Ctx<'_>, world: WorldHandle, pos: BlockPos) -> Result<()> {
        if !marked(ctx, world, pos)? {
            return Ok(());
        }
        mark(ctx, world, pos, false)?;
        let now = Instant::now();
        let mut broken = lock(&self.broken);
        broken.retain(|(_, _, at)| now.duration_since(*at) < Duration::from_secs(1));
        broken.push((World(world), spot(pos), now));
        Ok(())
    }

    /// Whether a player placed the block (or the one that broke there just now).
    #[must_use]
    pub fn is_placed(&self, ctx: &Ctx<'_>, world: WorldHandle, pos: BlockPos) -> bool {
        let recent = lock(&self.broken)
            .iter()
            .any(|(w, p, at)| *w == World(world) && *p == spot(pos) && at.elapsed() < Duration::from_secs(1));
        recent || marked(ctx, world, pos).unwrap_or(false)
    }
}
