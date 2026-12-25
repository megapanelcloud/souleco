//! Which item entity gets what after the effects changed the drops. A stack a block or mob only
//! held stays as it is; only the rest goes through the effects.

use soulshale_plugin::prelude::*;

/// A stack of items.
pub trait Pile: Sized {
    /// How many.
    fn amount(&self) -> u32;
    /// A copy of another size.
    fn sized(&self, amount: u32) -> Option<Self>;
    /// Which item and how many: two equal marks are an unchanged stack.
    fn mark(&self) -> (Option<Key>, u32);
}

impl Pile for ItemStack {
    fn amount(&self) -> u32 {
        self.count().unwrap_or(0)
    }

    fn sized(&self, amount: u32) -> Option<ItemStack> {
        let copy = self.try_clone().ok()?;
        copy.set_count(amount).ok()?;
        Some(copy)
    }

    fn mark(&self) -> (Option<Key>, u32) {
        (self.kind().ok(), self.amount())
    }
}

/// What becomes of an item entity.
#[derive(Debug, PartialEq, Eq)]
pub enum Back<P> {
    /// It stays as it is.
    Keep,
    /// It gets this stack.
    Set(P),
    /// It gets the first stack; the second needs an entity of its own, but only once the first
    /// is in place, or it would exist twice.
    Split(P, P),
    /// Nothing is left of it.
    Remove,
}

/// What the effects made of the item entities.
#[derive(Debug)]
pub struct Settled<P> {
    /// One per stack that was there.
    pub back: Vec<Back<P>>,
    /// New stacks, which need an entity of their own.
    pub extra: Vec<P>,
}

/// Runs `change` over the part of each stack that is not held. `change` changes stacks where
/// they are and adds new ones at the end.
pub fn settle<P: Pile>(
    stacks: &[P],
    held: &[u32],
    change: impl FnOnce(&mut Vec<P>) -> Result<()>,
) -> Result<Settled<P>> {
    let mut loot = Vec::new();
    // For each stack its place in `loot` and what that looked like.
    let mut places = Vec::with_capacity(stacks.len());
    for (i, stack) in stacks.iter().enumerate() {
        let free = stack.amount().saturating_sub(held.get(i).copied().unwrap_or(0));
        let part = (free > 0).then(|| stack.sized(free)).flatten();
        places.push(part.as_ref().map(|p| (loot.len(), p.mark())));
        loot.extend(part);
    }
    let given = loot.len();
    change(&mut loot)?;
    let mut loot: Vec<Option<P>> = loot.into_iter().map(Some).collect();
    let mut extra = Vec::new();
    let mut back = Vec::with_capacity(stacks.len());
    for (i, place) in places.into_iter().enumerate() {
        let changed = place.and_then(|(at, mark)| {
            let now = loot.get_mut(at)?;
            now.as_ref().is_some_and(|p| p.mark() != mark).then(|| now.take()).flatten()
        });
        let Some(now) = changed else {
            back.push(Back::Keep);
            continue;
        };
        let kept = held.get(i).copied().unwrap_or(0);
        let left = now.amount() > 0;
        back.push(match (kept > 0).then(|| stacks.get(i).and_then(|s| s.sized(kept))).flatten() {
            Some(part) if left => Back::Split(part, now),
            Some(part) => Back::Set(part),
            None if left => Back::Set(now),
            None => Back::Remove,
        });
    }
    extra.extend(loot.into_iter().skip(given).flatten().filter(|p| p.amount() > 0));
    Ok(Settled { back, extra })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Fake(&'static str, u32);

    impl Pile for Fake {
        fn amount(&self) -> u32 {
            self.1
        }
        fn sized(&self, amount: u32) -> Option<Fake> {
            Some(Fake(self.0, amount))
        }
        fn mark(&self) -> (Option<Key>, u32) {
            (None, self.1)
        }
    }

    #[allow(clippy::ptr_arg, reason = "the signature `settle` takes")]
    fn double(loot: &mut Vec<Fake>) -> Result<()> {
        loot.iter_mut().for_each(|p| p.1 *= 2);
        Ok(())
    }

    #[test]
    fn what_was_only_held_is_never_multiplied() {
        let done = settle(&[Fake("a", 3), Fake("b", 2), Fake("c", 5)], &[0, 2, 1], double).unwrap();
        let split = Back::Split(Fake("c", 1), Fake("c", 8));
        assert_eq!(done.back, [Back::Set(Fake("a", 6)), Back::Keep, split]);
        assert!(done.extra.is_empty());
    }

    #[test]
    fn untouched_stacks_stay_and_new_ones_are_extra() {
        let done = settle(&[Fake("a", 3), Fake("b", 1)], &[0, 0], |loot| {
            loot[1].1 = 0;
            loot.push(Fake("new", 1));
            Ok(())
        })
        .unwrap();
        assert_eq!(done.back, [Back::Keep, Back::Remove]);
        assert_eq!(done.extra, [Fake("new", 1)]);
    }
}
