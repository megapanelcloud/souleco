//! What happens over time: static triggers, polling, auras and holders for a time.

use super::*;

impl Engine {
    /// Starts and stops the timers a player's effects need. Most players need none.
    pub(super) fn schedule(self: &Arc<Self>, state: &Arc<PlayerState>, set: &ActiveSet) {
        let owner = Owner::of_entity(state.uuid);
        {
            let mut tasks = lock(&state.tasks);
            tasks.retain(|(period, task)| {
                let keep = set.periods.contains(period);
                if !keep {
                    let _ = task.cancel();
                }
                keep
            });
            for period in &set.periods {
                if tasks.iter().any(|(p, _)| p == period) {
                    continue;
                }
                let (engine, player, period) = (Arc::clone(self), state.uuid, *period);
                let ticks = u64::from(period);
                let task = scheduler::every(owner, ticks, ticks, move |ctx| {
                    engine.tick(ctx, player, period);
                    Ok(())
                });
                match task {
                    Ok(task) => tasks.push((period, task)),
                    Err(e) => soulshale_plugin::warn!("could not start a timer: {e}"),
                }
            }
        }
        let mut polling = lock(&state.polling);
        if set.poll && polling.is_none() {
            let (engine, player) = (Arc::clone(self), state.uuid);
            *polling = scheduler::every(owner, 10, 10, move |ctx| {
                engine.poll(ctx, player);
                Ok(())
            })
            .ok();
        } else if !set.poll
            && let Some(task) = polling.take()
        {
            let _ = task.cancel();
        }
    }

    pub(super) fn tick(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid, period: u32) {
        let Some(set) = self.wants(player, TriggerKind::Static.bit()) else {
            return;
        };
        let Some(mut t) = self.quiet(ctx, player) else {
            return;
        };
        self.run_where(&set, &mut t, |b| b.period == period);
    }

    /// Checks permanent effects with conditions again.
    pub fn poll(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) {
        let Some(state) = self.player(player) else {
            return;
        };
        let set = state.active();
        if !set.poll {
            return;
        }
        self.give_auras(ctx, player, &set);
        if set.has_passive(Passive::AddStat)
            || set.has_passive(Passive::MultiplyStat)
            || set.has_passive(Passive::MultiplyAllStats)
        {
            self.rebuild(ctx, &state);
        } else {
            self.apply_attributes(ctx, &state, &set);
        }
    }

    pub(super) fn give_auras(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid, set: &ActiveSet) {
        if !set.holders.iter().any(|a| !a.holder.auras.is_empty()) {
            return;
        }
        let Some(mut t) = self.quiet(ctx, player) else {
            return;
        };
        let Ok(at) = ctx.entity(player).location() else {
            return;
        };
        for active in &set.holders {
            (t.level, t.slot) = (active.level, active.slot);
            if active.holder.auras.is_empty() || !passes(&active.holder.conditions, &t) {
                continue;
            }
            for aura in &active.holder.auras {
                if !passes(&aura.conditions, &t) {
                    continue;
                }
                let radius = aura.radius.eval(&t).clamp(0.0, 64.0);
                let near = ctx.world(at.world).entities_near(at.pos, radius, self.keys.player);
                for other in near.unwrap_or_default() {
                    let gift =
                        Active { holder: Arc::clone(&aura.holder), level: active.level, slot: Slot::None };
                    // A little longer than the pause between two checks.
                    self.give_temporary(ctx, other, gift, 15);
                }
            }
        }
    }

    /// Gives a player a holder for some ticks. Giving it again extends it.
    pub fn give_temporary(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid, active: Active, ticks: u64) {
        let Some(state) = self.player(player) else {
            return;
        };
        let until = Instant::now() + Duration::from_millis(ticks.min(20 * 60 * 60 * 24) * 50);
        let extended = {
            let mut temporary = lock(&state.temporary);
            match temporary.iter_mut().find(|t| t.active.holder.uid == active.holder.uid) {
                Some(t) => {
                    t.until = t.until.max(until);
                    let same_level = t.active.level.to_bits() == active.level.to_bits();
                    t.active = active;
                    same_level
                }
                None => {
                    temporary.push(Temporary { active, until });
                    false
                }
            }
        };
        if !extended {
            self.rebuild(ctx, &state);
            self.end_temporary(&state, until);
        }
    }

    /// Rebuilds once the earliest temporary holder ends. A player has one such timer at most.
    pub(super) fn end_temporary(self: &Arc<Self>, state: &Arc<PlayerState>, at: Instant) {
        {
            let mut ending = lock(&state.ending);
            if ending.is_some_and(|planned| planned <= at) {
                return;
            }
            *ending = Some(at);
        }
        let left = at.saturating_duration_since(Instant::now()).as_millis() / 50;
        let ticks = u64::try_from(left).unwrap_or(0) + 1;
        let (engine, state) = (Arc::clone(self), Arc::clone(state));
        let _ = scheduler::run_on(Owner::of_entity(state.uuid), ticks, move |ctx| {
            {
                let mut ending = lock(&state.ending);
                // An earlier end was planned after this one.
                if *ending != Some(at) {
                    return Ok(());
                }
                *ending = None;
            }
            let now = Instant::now();
            let (ended, next) = {
                let temporary = lock(&state.temporary);
                let ended = temporary.iter().any(|t| t.until <= now);
                (ended, temporary.iter().map(|t| t.until).filter(|u| *u > now).min())
            };
            if ended {
                engine.rebuild(ctx, &state);
            }
            if let Some(next) = next {
                engine.end_temporary(&state, next);
            }
            Ok(())
        });
    }
}
