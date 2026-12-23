//! Which talismans a player has at work.

use super::*;

impl Source for Carried {
    fn slots(&self) -> SlotSet {
        let state = self.0.state();
        if state.book.is_empty() {
            SlotSet::default()
        } else if state.settings.offhand_only {
            SlotSet { equipment: 2, inventory: 0 }
        } else if state.settings.inventory {
            SlotSet { equipment: 0, inventory: (1 << inv::SLOTS) - 1 }
        } else {
            SlotSet::default()
        }
    }

    fn item(&self, _q: &Query<'_>, slot: Slot, stack: &ItemStack, out: &mut Vec<Active>) {
        let Ok(kind) = stack.kind() else {
            return;
        };
        let state = self.0.state();
        if state.book.kinds.contains(&kind) {
            if let Some(id) = carried::id(stack) {
                state.push(&id, slot, out);
            }
        } else if state.boxes.contains(&kind) {
            for id in carried::inside(stack) {
                state.push(&id, slot, out);
            }
        }
    }

    fn other(&self, q: &Query<'_>, out: &mut Vec<Active>) {
        let state = self.0.state();
        if state.book.is_empty() {
            return;
        }
        let carrier = self.0.carrier(q.ctx, q.player);
        for id in &carrier.bag {
            state.push(id, Slot::None, out);
        }
        let from_bag = out.len();
        for id in &carrier.ender {
            state.push(id, Slot::None, out);
        }
        if let Some(carrier) = lock(&self.0.carriers).get_mut(&id(q.player)) {
            carrier.from_bag = from_bag;
        }
    }

    fn merge(&self, player: Uuid, found: &[Active], out: &mut Vec<Active>) {
        if found.is_empty() {
            return;
        }
        let state = self.0.state();
        let from_bag = lock(&self.0.carriers).get(&id(player)).map_or(0, |c| c.from_bag);
        // The bag counts first, then the inventory slot by slot, then the ender chest.
        let mut loose = 0;
        let mut order: Vec<(usize, book::Index, &Active)> = found
            .iter()
            .filter_map(|active| {
                let place = match active.slot {
                    Slot::Inventory(n) => 1 + usize::from(n),
                    Slot::None => {
                        loose += 1;
                        if loose <= from_bag { 0 } else { usize::MAX }
                    }
                    _ => 1,
                };
                Some((place, state.book.of_holder(active.holder.uid)?, active))
            })
            .collect();
        order.sort_by_key(|(place, ..)| *place);
        let indexes: Vec<book::Index> = order.iter().map(|(_, index, _)| *index).collect();
        let limit = self.0.limit(player, &state);
        for place in state.book.working(&indexes, limit, state.settings.top_only) {
            out.extend(order.get(place).map(|(.., active)| (*active).clone()));
        }
    }

    fn left(&self, player: Uuid) {
        lock(&self.0.carriers).remove(&id(player));
    }
}

impl State {
    pub(super) fn push(&self, id: &str, slot: Slot, out: &mut Vec<Active>) {
        if let Some(talisman) = self.book.find(id) {
            let holder = Arc::clone(&talisman.holder);
            out.push(Active { holder, level: f64::from(talisman.level), slot });
        }
    }

    pub(super) fn reads_ender_chest(&self) -> bool {
        self.settings.enderchest && !self.settings.offhand_only && !self.book.is_empty()
    }

    pub(super) fn asks_permissions(&self) -> bool {
        (self.settings.limit == 0 || self.settings.bag.size == 0) && !self.book.is_empty()
    }
}
