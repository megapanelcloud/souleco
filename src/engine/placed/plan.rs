//! Where the mark of a block lives and where marks go when pistons move blocks. No server calls.

use soulshale_plugin::prelude::BlockPos;

use crate::core::util::{FastSet, spot};

/// The words of one chunk section: 4096 blocks, one bit each.
pub const WORDS: usize = 64;
/// The most blocks a sticky piston is taken to drag along.
const MAX_DRAGGED: usize = 64;

/// The section a block is in, and its word and bit there.
#[must_use]
pub fn section_bit(pos: BlockPos) -> (i32, usize, u32) {
    let index = ((pos.y & 15) << 8 | (pos.z & 15) << 4 | (pos.x & 15)).unsigned_abs();
    (pos.y >> 4, (index / 64) as usize, index % 64)
}

/// Whether a bit of a section is set.
#[must_use]
pub fn bit(words: &[i64], word: usize, bit: u32) -> bool {
    words.get(word).is_some_and(|w| w & (1 << bit) != 0)
}

/// Sets or clears a bit of a section; whether that changed anything.
pub fn set_bit(words: &mut Vec<i64>, word: usize, at: u32, value: bool) -> bool {
    if bit(words, word, at) == value {
        return false;
    }
    words.resize(WORDS, 0);
    if let Some(w) = words.get_mut(word) {
        *w ^= 1 << at;
    }
    true
}

pub fn offset(pos: BlockPos, (x, y, z): (i32, i32, i32)) -> BlockPos {
    BlockPos { x: pos.x + x, y: pos.y + y, z: pos.z + z }
}

/// What to write when blocks move one step, from whether each was marked before. All places that
/// are left are cleared first, as one block moves where another was.
#[must_use]
pub fn moved(blocks: &[(BlockPos, bool)], step: (i32, i32, i32)) -> Vec<(BlockPos, bool)> {
    let cleared = blocks.iter().map(|&(pos, _)| (pos, false));
    cleared.chain(blocks.iter().map(|&(pos, marked)| (offset(pos, step), marked))).collect()
}

/// What a sticky piston finds where it pulls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Air,
    Block,
    Slime,
    Honey,
}

/// The blocks that may move when a sticky piston pulls the one at `start` by `step`: that one, what
/// is in front of each moving block and what slime or honey drags along. `skip` are the places of
/// the piston itself. It errs on the side of too many, which only ever marks more blocks.
pub fn dragged<E>(
    start: BlockPos,
    step: (i32, i32, i32),
    skip: [BlockPos; 2],
    mut piece: impl FnMut(BlockPos) -> Result<Piece, E>,
) -> Result<Vec<BlockPos>, E> {
    const SIDES: [(i32, i32, i32); 6] = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];
    let mut seen: FastSet<_> = skip.into_iter().map(spot).collect();
    let mut found = Vec::new();
    let mut open = vec![(start, None)];
    while let Some((pos, from)) = open.pop() {
        if found.len() >= MAX_DRAGGED || seen.contains(&spot(pos)) {
            continue;
        }
        let own = piece(pos)?;
        // Slime and honey do not stick to each other.
        let unstuck =
            matches!((from, own), (Some(Piece::Slime), Piece::Honey) | (Some(Piece::Honey), Piece::Slime));
        if own == Piece::Air || unstuck {
            continue;
        }
        seen.insert(spot(pos));
        found.push(pos);
        open.push((offset(pos, step), None));
        if matches!(own, Piece::Slime | Piece::Honey) {
            open.extend(SIDES.iter().map(|&side| (offset(pos, side), Some(own))));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos { x, y, z }
    }

    #[test]
    fn every_block_of_a_section_has_its_own_bit() {
        let mut words = Vec::new();
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    let (section, word, b) = section_bit(at(x - 32, y - 64, z + 160));
                    assert_eq!(section, -4);
                    assert!(set_bit(&mut words, word, b, true));
                }
            }
        }
        assert_eq!(words, vec![-1_i64; WORDS]);
    }

    #[test]
    fn marks_move_with_their_blocks_over_a_chunk_border() {
        let mut world: FastSet<_> = [spot(at(14, 5, 0)), spot(at(16, 5, 0))].into_iter().collect();
        // A placed block at 14, a natural one at 15, and a stale mark where the second one goes.
        let blocks: Vec<_> = [at(14, 5, 0), at(15, 5, 0)].map(|p| (p, world.contains(&spot(p)))).to_vec();
        for (pos, marked) in moved(&blocks, (1, 0, 0)) {
            if marked {
                world.insert(spot(pos));
            } else {
                world.remove(&spot(pos));
            }
        }
        assert_eq!(world.into_iter().collect::<Vec<_>>(), [spot(at(15, 5, 0))]);
    }

    #[test]
    fn a_sticky_piston_drags_slime_structures() {
        // A piston at 0 pulls west: slime at 2 with blocks above and beyond, honey beside it.
        let piece = |p: BlockPos| {
            Ok::<_, ()>(match (p.x, p.y, p.z) {
                (2, 0, 0) => Piece::Slime,
                (2, 1, 0) | (3, 0, 0) => Piece::Block,
                (2, 0, 1) => Piece::Honey,
                _ => Piece::Air,
            })
        };
        let found = dragged(at(2, 0, 0), (-1, 0, 0), [at(0, 0, 0), at(1, 0, 0)], piece).unwrap();
        let mut found: Vec<_> = found.into_iter().map(|p| (p.x, p.y, p.z)).collect();
        found.sort_unstable();
        assert_eq!(found, [(2, 0, 0), (2, 1, 0), (3, 0, 0)]);
    }
}
