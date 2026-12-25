//! The room left in a player's inventory, so that telekinesis fetches only what fits.

use soulshale_plugin::prelude::*;

use crate::engine::settle::Pile;

/// A stack that can tell what it stacks with.
pub trait Stackable: Pile {
    /// Whether both go on one stack.
    fn like(&self, other: &Self) -> bool;
    /// How many go on one stack.
    fn most(&self) -> u32;
}

impl Stackable for ItemStack {
    fn like(&self, other: &ItemStack) -> bool {
        self.same(other).unwrap_or(false)
    }

    fn most(&self) -> u32 {
        let most = self.component("minecraft:max_stack_size").ok().and_then(|n| n.parse().ok());
        most.unwrap_or(1)
    }
}

/// The slots that take picked up items.
pub struct Room<P> {
    taken: Vec<P>,
    empty: usize,
}

impl<P: Stackable> Room<P> {
    /// From the stacks of the storage slots and of the off hand, empty ones included.
    pub fn new(storage: impl IntoIterator<Item = P>, off_hand: Option<P>) -> Room<P> {
        let (mut taken, mut empty) = (Vec::new(), 0);
        for stack in storage {
            if stack.amount() == 0 {
                empty += 1;
            } else {
                taken.push(stack);
            }
        }
        // An empty off hand takes nothing that is picked up.
        taken.extend(off_hand.filter(|stack| stack.amount() > 0));
        Room { taken, empty }
    }

    /// Whether the whole stack fits; its room is used up then.
    pub fn take(&mut self, stack: &P) -> bool {
        let most = stack.most().max(1);
        let free = |other: &P| if other.like(stack) { most.saturating_sub(other.amount()) } else { 0 };
        let space: Vec<u32> = self.taken.iter().map(free).collect();
        let empty = u64::try_from(self.empty).unwrap_or(0) * u64::from(most);
        let mut left = stack.amount();
        if u64::from(left) > space.iter().map(|&n| u64::from(n)).sum::<u64>() + empty {
            return false;
        }
        for (other, space) in self.taken.iter_mut().zip(space) {
            let fits = space.min(left);
            if fits > 0
                && let Some(more) = other.sized(other.amount() + fits)
            {
                *other = more;
                left -= fits;
            }
        }
        while left > 0 && self.empty > 0 {
            let fits = left.min(most);
            self.taken.extend(stack.sized(fits));
            self.empty -= 1;
            left -= fits;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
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

    impl Stackable for Fake {
        fn like(&self, other: &Fake) -> bool {
            self.0 == other.0
        }
        fn most(&self) -> u32 {
            if self.0 == "pearl" { 16 } else { 64 }
        }
    }

    const NONE: Fake = Fake("", 0);

    #[test]
    fn a_full_inventory_takes_only_what_stacks_onto_it() {
        let mut room = Room::new([Fake("dirt", 64), Fake("stone", 62)], Some(NONE));
        assert!(!room.take(&Fake("iron", 1)));
        assert!(!room.take(&Fake("stone", 3)));
        assert!(room.take(&Fake("stone", 2)));
        assert!(!room.take(&Fake("stone", 1)));
    }

    #[test]
    fn empty_slots_fill_up_one_after_the_other() {
        let mut room = Room::new([NONE, NONE], None);
        assert!(room.take(&Fake("pearl", 20)));
        assert!(!room.take(&Fake("pearl", 13)));
        assert!(room.take(&Fake("pearl", 12)));
        assert!(!room.take(&Fake("dirt", 1)));
    }

    #[test]
    fn the_off_hand_takes_only_more_of_what_it_holds() {
        let mut room = Room::new([Fake("dirt", 64)], Some(Fake("torch", 1)));
        assert!(!room.take(&Fake("iron", 1)));
        assert!(room.take(&Fake("torch", 63)));
    }
}
