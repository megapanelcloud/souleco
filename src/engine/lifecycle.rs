//! Joining, leaving and finding the holders of a player.

use super::*;

/// Raises the health of a player to what it was, once the changes to the maximum are made.
pub(super) fn restore_health(player: Uuid, health: f64) {
    let task = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
        let entity = ctx.entity(player);
        let (now, wanted) = (entity.health()?, health.min(entity.max_health()?));
        if now > 0.0 && now < wanted {
            entity.set_health(wanted)?;
        }
        Ok(())
    });
    if let Err(e) = task {
        util::failed("the health of a player", &e);
    }
}

impl Engine {
    /// Starts keeping a player who joined and finds all their holders.
    pub fn join(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) {
        let count = read(&self.sources).len();
        let state = Arc::new(PlayerState::new(player, count));
        write(&self.players).insert(util::id(player), Arc::clone(&state));
        // Loading cuts the health to the maximum without the bonus.
        let entity = ctx.entity(player);
        let saved = entity.get_data::<f64>(HEALTH_KEY).ok().flatten();
        if saved.is_some() {
            let _ = entity.remove_data(HEALTH_KEY);
        }
        // A crash may have left modifiers behind, and with them the health they allowed.
        let health = saved.or_else(|| entity.health().ok().filter(|h| *h > ORDINARY_HEALTH));
        attributes::clear(ctx, player, &self.attributes);
        self.refresh_all(ctx, player);
        if let Some(health) = health {
            restore_health(player, health);
        }
    }

    /// Finds the holders of a player who respawned. One with full health has the bonus filled, too.
    pub fn respawned(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) {
        let entity = ctx.entity(player);
        let full = matches!((entity.health(), entity.max_health()), (Ok(h), Ok(max)) if h >= max);
        self.refresh_all(ctx, player);
        if full && self.player(player).is_some_and(|s| attributes::has_health(&lock(&s.attributes))) {
            restore_health(player, f64::MAX);
        }
    }

    /// Forgets a player who leaves and takes back what the engine changed about them.
    pub fn leave(&self, ctx: &Ctx<'_>, player: Uuid) {
        self.menus.forget(player);
        let sources = read(&self.sources).clone();
        for source in &sources {
            source.left(player);
        }
        let Some(state) = write(&self.players).remove(&util::id(player)) else {
            return;
        };
        Self::stop_tasks(&state);
        let applied = std::mem::take(&mut *lock(&state.attributes));
        if attributes::has_health(&applied) {
            let entity = ctx.entity(player);
            if let Ok(health) = entity.health()
                && health > ORDINARY_HEALTH
                && let Err(e) = entity.put_data(HEALTH_KEY, health)
            {
                util::failed("the health of a player", &e);
            }
        }
        attributes::apply(ctx, player, &self.attributes, &applied, Totals::new());
    }

    pub(super) fn stop_tasks(state: &PlayerState) {
        let tasks = std::mem::take(&mut *lock(&state.tasks));
        for task in tasks.into_iter().map(|(_, t)| t).chain(lock(&state.polling).take()) {
            let _ = task.cancel();
        }
    }

    /// Finds every holder of a player again (join, new world, respawn, reload).
    pub fn refresh_all(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) {
        let Some(state) = self.player(player) else {
            return;
        };
        let sources = read(&self.sources).clone();
        let query = Query { engine: self, ctx, player };
        let mut found = vec![Vec::new(); sources.len()];
        let wanted = sources.iter().fold(SlotSet::default(), |s, src| s.union(src.slots()));
        if !wanted.is_empty() {
            let held = inv::number(ctx, player, Slot::MainHand).ok().flatten();
            for (n, stack) in inv::special(ctx, player).unwrap_or_default() {
                // An equipped item counts for its equipment slot and for its number.
                let equipment = Slot::equipment_at(n, held);
                for slot in equipment.into_iter().chain([Slot::Inventory(n)]) {
                    for (source, out) in sources.iter().zip(&mut found) {
                        if source.slots().contains(slot) {
                            source.item(&query, slot, &stack, out);
                        }
                    }
                }
            }
        }
        for (source, out) in sources.iter().zip(&mut found) {
            source.other(&query, out);
        }
        *lock(&state.found) = found;
        self.rebuild(ctx, &state);
    }

    /// Reads one slot again after the server reported a change.
    pub fn refresh_slot(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid, slot: Slot) {
        let Some(state) = self.player(player) else {
            return;
        };
        let sources = read(&self.sources).clone();
        if !sources.iter().any(|s| s.slots().contains(slot)) {
            return;
        }
        let Ok(stack) = inv::special_at(ctx, player, slot) else {
            return;
        };
        let query = Query { engine: self, ctx, player };
        let mut changed = false;
        for (i, source) in sources.iter().enumerate() {
            if !source.slots().contains(slot) {
                continue;
            }
            let mut fresh = Vec::new();
            if let Some(stack) = &stack {
                source.item(&query, slot, stack, &mut fresh);
            }
            let mut found = lock(&state.found);
            let Some(list) = found.get_mut(i) else {
                continue;
            };
            let old: Vec<Active> = list.iter().filter(|a| a.slot == slot).cloned().collect();
            if !same(&old, &fresh) {
                list.retain(|a| a.slot != slot);
                list.append(&mut fresh);
                changed = true;
            }
        }
        if changed {
            self.rebuild(ctx, &state);
        }
    }

    /// Asks one source again for the holders that come from no slot.
    pub fn refresh(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid, source: usize) {
        let Some(state) = self.player(player) else {
            return;
        };
        let Some(asked) = read(&self.sources).get(source).cloned() else {
            return;
        };
        let mut fresh = Vec::new();
        asked.other(&Query { engine: self, ctx, player }, &mut fresh);
        if let Some(list) = lock(&state.found).get_mut(source) {
            list.retain(|a| a.slot != Slot::None);
            list.append(&mut fresh);
        }
        self.rebuild(ctx, &state);
    }

    /// Puts the holders of all sources together and applies permanent effects.
    pub(super) fn rebuild(self: &Arc<Self>, ctx: &Ctx<'_>, state: &Arc<PlayerState>) {
        let sources = read(&self.sources).clone();
        let mut holders = Vec::new();
        {
            let found = lock(&state.found).clone();
            for (source, found) in sources.iter().zip(&found) {
                source.merge(state.uuid, found, &mut holders);
            }
        }
        let now = Instant::now();
        {
            let mut temporary = lock(&state.temporary);
            temporary.retain(|t| t.until > now);
            holders.extend(temporary.iter().map(|t| t.active.clone()));
        }
        let mut set = ActiveSet::new(holders);
        let query = Query { engine: self, ctx, player: state.uuid };
        let mut derived = Vec::new();
        for source in &sources {
            source.derived(&query, &set, &mut derived);
        }
        if !derived.is_empty() {
            let mut holders = std::mem::take(&mut set.holders);
            holders.append(&mut derived);
            set = ActiveSet::new(holders);
        }
        let set = Arc::new(set);
        *write(&state.active) = Arc::clone(&set);
        self.apply_attributes(ctx, state, &set);
        self.schedule(state, &set);
    }

    pub(super) fn quiet<'a>(self: &'a Arc<Self>, ctx: &'a Ctx<'a>, player: Uuid) -> Option<Trigger<'a>> {
        let world = ctx.entity(player).location().ok()?.world;
        Some(Trigger::new(self, ctx, TriggerData::new(TriggerKind::Static, world, player)))
    }

    pub(super) fn apply_attributes(self: &Arc<Self>, ctx: &Ctx<'_>, state: &PlayerState, set: &ActiveSet) {
        let mut totals = Totals::new();
        if set.holders.iter().any(|a| !a.holder.attributes.is_empty()) {
            let Some(mut t) = self.quiet(ctx, state.uuid) else {
                return;
            };
            for active in set.holders.iter().filter(|a| !a.holder.attributes.is_empty()) {
                (t.level, t.slot) = (active.level, active.slot);
                if !passes(&active.holder.conditions, &t) {
                    continue;
                }
                for entry in &active.holder.attributes {
                    if passes(&entry.conditions, &t) {
                        attributes::accumulate(&mut totals, entry.attribute, entry.value.eval(&t));
                    }
                }
            }
        }
        let applied = lock(&state.attributes).clone();
        if applied.is_empty() && totals.is_empty() {
            return;
        }
        let now = attributes::apply(ctx, state.uuid, &self.attributes, &applied, totals);
        *lock(&state.attributes) = now;
    }
}
