//! The totals of permanent effects.

use super::*;

impl Engine {
    pub(super) fn fold_passive(
        self: &Arc<Self>,
        ctx: &Ctx<'_>,
        player: Uuid,
        kind: Passive,
        param: u32,
        start: f64,
        join: fn(f64, f64) -> f64,
    ) -> f64 {
        if self.used_passives.load(Ordering::Acquire) & (1 << kind as u8) == 0 {
            return start;
        }
        let Some(set) = self.player(player).map(|s| s.active()) else {
            return start;
        };
        self.fold_passive_in(ctx, player, &set, kind, param, start, join)
    }

    #[allow(clippy::too_many_arguments, reason = "private helper of three callers")]
    pub(super) fn fold_passive_in(
        self: &Arc<Self>,
        ctx: &Ctx<'_>,
        player: Uuid,
        set: &ActiveSet,
        kind: Passive,
        param: u32,
        start: f64,
        join: fn(f64, f64) -> f64,
    ) -> f64 {
        if !set.has_passive(kind) {
            return start;
        }
        match self.quiet(ctx, player) {
            Some(t) => Self::fold(t, set, kind, param, start, join),
            None => start,
        }
    }

    pub(super) fn fold(
        mut t: Trigger<'_>,
        set: &ActiveSet,
        kind: Passive,
        param: u32,
        start: f64,
        join: fn(f64, f64) -> f64,
    ) -> f64 {
        let mut total = start;
        for (active, entry) in set.passives(kind) {
            if entry.param != param && entry.param != 0 {
                continue;
            }
            (t.level, t.slot) = (active.level, active.slot);
            if passes(&active.holder.conditions, &t) && passes(&entry.conditions, &t) {
                total = join(total, entry.value.eval(&t));
            }
        }
        total
    }

    /// The product of all permanent effects of a kind; 1 without one. An effect without a
    /// parameter counts for every parameter.
    pub fn multiplier(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid, kind: Passive, param: u32) -> f64 {
        self.fold_passive(ctx, player, kind, param, 1.0, |a, b| a * b)
    }

    /// [`multiplier`](Self::multiplier) for an event that gives no access to the worlds. A
    /// condition that looks at the player does not hold there.
    pub fn multiplier_at(
        self: &Arc<Self>,
        ctx: &Ctx<'_>,
        world: WorldHandle,
        player: Uuid,
        kind: Passive,
    ) -> f64 {
        match self.player(player).map(|s| s.active()).filter(|s| s.has_passive(kind)) {
            Some(set) => {
                let t = Trigger::new(self, ctx, TriggerData::new(TriggerKind::Static, world, player));
                Self::fold(t, &set, kind, 0, 1.0, |a, b| a * b)
            }
            None => 1.0,
        }
    }

    /// The sum of all permanent effects of a kind; 0 without one.
    pub fn total(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid, kind: Passive, param: u32) -> f64 {
        self.fold_passive(ctx, player, kind, param, 0.0, |a, b| a + b)
    }

    /// [`multiplier`](Self::multiplier) (`product`) or [`total`](Self::total) of a given set, for
    /// [`Source::derived`].
    pub fn passive_in(
        self: &Arc<Self>,
        q: &Query<'_>,
        set: &ActiveSet,
        kind: Passive,
        param: u32,
        product: bool,
    ) -> f64 {
        let (start, join): (f64, fn(f64, f64) -> f64) =
            if product { (1.0, |a, b| a * b) } else { (0.0, |a, b| a + b) };
        self.fold_passive_in(q.ctx, q.player, set, kind, param, start, join)
    }
}
