//! Running blocks of effects through their gates.

use super::*;
use crate::core::i18n;

/// Whether the item of a trigger is the one in a slot; true for holders without a slot.
pub(super) fn is_item_of(slot: Slot, t: &Trigger<'_>) -> bool {
    let (Some(item), true) = (t.item, slot != Slot::None) else {
        return true;
    };
    let stack = inv::get(t.ctx, t.data.player, slot);
    stack.is_ok_and(|s| s.same(&lent(item)).unwrap_or(false))
}

/// Whether all tests pass.
#[must_use]
pub fn passes(tests: &[Test], t: &Trigger<'_>) -> bool {
    tests.iter().all(|test| test.passes(t))
}

impl Engine {
    /// Runs every effect of a player that reacts to the trigger.
    pub fn run(self: &Arc<Self>, set: &ActiveSet, t: &mut Trigger<'_>) {
        self.run_where(set, t, |_| true);
    }

    /// Builds the trigger and runs it only if the player has an effect for it. For triggers whose
    /// outcome nobody reads.
    pub fn fire(self: &Arc<Self>, ctx: &Ctx<'_>, data: TriggerData) {
        if let Some(set) = self.wants(data.player, data.kind.bit()) {
            self.run(&set, &mut Trigger::new(self, ctx, data));
        }
    }

    pub(super) fn run_where(
        self: &Arc<Self>,
        set: &ActiveSet,
        t: &mut Trigger<'_>,
        wanted: impl Fn(&Block) -> bool,
    ) {
        for (active, index, block) in set.blocks(t.data.kind) {
            if !wanted(block) {
                continue;
            }
            // Wear only concerns the item that has the effect.
            if t.data.kind == TriggerKind::DamageItem && !is_item_of(active.slot, t) {
                continue;
            }
            (t.level, t.slot) = (active.level, active.slot);
            if passes(&active.holder.conditions, t) {
                self.run_block(t, block, Some((active, index)));
            }
        }
    }

    /// Runs blocks that wait for no trigger (level-up effects, chains) with a given level.
    pub fn run_blocks(self: &Arc<Self>, t: &mut Trigger<'_>, blocks: &[Block], level: f64) -> bool {
        let before = std::mem::replace(&mut t.level, level);
        let any = self.run_chain(t, blocks);
        t.level = before;
        any
    }

    pub(super) fn run_chain(self: &Arc<Self>, t: &mut Trigger<'_>, blocks: &[Block]) -> bool {
        let mut any = false;
        for block in blocks {
            any |= self.run_block(t, block, None);
        }
        any
    }

    /// Runs one block through its gates. `from` is its place in an active holder, for cooldowns
    /// and counters; blocks inside a chain have none and share those of the chain.
    pub(super) fn run_block(
        self: &Arc<Self>,
        t: &mut Trigger<'_>,
        block: &Block,
        from: Option<(&Active, usize)>,
    ) -> bool {
        if !passes(&block.filters, t) || !passes(&block.conditions, t) {
            return false;
        }
        if block.require.as_ref().is_some_and(|r| r.eval(t) == 0.0) || !util::roll(block.chance.eval(t)) {
            return false;
        }
        let gated = block.every > 1 || block.cooldown != Num::Const(0.0);
        let (state, key) = match from {
            Some((a, i)) if gated => (self.player(t.data.player), u64::from(a.holder.uid) << 16 | i as u64),
            _ => (None, 0),
        };
        if let Some(state) = &state {
            if block.every > 1 {
                let mut counters = lock(&state.counters);
                // Those of an earlier configuration stay behind; there is no need to be exact.
                if counters.len() >= 256 {
                    counters.clear();
                }
                let count = counters.entry(key).or_insert(0);
                *count += 1;
                if *count < block.every {
                    return false;
                }
                *count = 0;
            }
            if block.cooldown != Num::Const(0.0) {
                let left = lock(&state.cooldowns)
                    .get(&key)
                    .and_then(|until| until.checked_duration_since(Instant::now()));
                if let Some(left) = left {
                    if block.cooldown_message {
                        self.tell_cooldown(t.data.player, left);
                    }
                    return false;
                }
            }
        }
        let costs = |only_ask: bool| {
            self.purse.get().is_none_or(|purse| {
                let mut each = block.costs.iter();
                each.all(|(name, amount)| purse.pay(t.data.player, *name, amount.eval(t), only_ask))
            })
        };
        if !block.costs.is_empty() && !(costs(true) && costs(false)) {
            return false;
        }
        let delay = block.delay.eval(t);
        let done = if delay >= 1.0 {
            self.run_later(t, block, delay)
        } else {
            self.run_body(t, &block.mutators, &block.body)
        };
        if done
            && let Some(state) = &state
            && block.cooldown != Num::Const(0.0)
        {
            let seconds = block.cooldown.eval(t).clamp(0.0, 1e7);
            let now = Instant::now();
            let mut cooldowns = lock(&state.cooldowns);
            if cooldowns.len() >= 64 {
                cooldowns.retain(|_, until| *until > now);
            }
            cooldowns.insert(key, now + Duration::from_secs_f64(seconds));
        }
        done
    }

    pub(super) fn tell_cooldown(&self, player: Uuid, left: Duration) {
        let settings = Arc::clone(&read(&self.settings));
        if settings.cooldown_message.is_empty() {
            return;
        }
        let seconds = left.as_secs_f64().ceil().to_string();
        let template = i18n::of(player).tr(&settings.cooldown_message);
        let message = text::fill_with(&template, &[("seconds", &seconds)]);
        let message = text::colored(&message);
        let _ = if settings.cooldown_action_bar {
            Player::new(player).action_bar(message)
        } else {
            Player::new(player).send(message)
        };
    }

    /// Runs the body after a delay.
    pub(super) fn run_later(self: &Arc<Self>, t: &Trigger<'_>, block: &Block, delay: f64) -> bool {
        let (engine, data, level, slot) = (Arc::clone(self), t.data, t.level, t.slot);
        let (mutators, body) = (Arc::clone(&block.mutators), Arc::clone(&block.body));
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped")]
        let ticks = delay.clamp(1.0, 72_000.0) as u64;
        scheduler::run_on(Owner::of_entity(data.player), ticks, move |ctx| {
            let mut t = Trigger::new(&engine, ctx, data);
            (t.level, t.slot) = (level, slot);
            engine.run_body(&mut t, &mutators, &body);
            Ok(())
        })
        .is_ok()
    }

    pub(super) fn run_body(self: &Arc<Self>, t: &mut Trigger<'_>, mutators: &[Mutator], body: &Body) -> bool {
        let before = t.data;
        if !mutators.iter().all(|m| self.mutate(t, *m)) {
            t.data = before;
            return false;
        }
        let done = match body {
            Body::One(effect) => match effect.run(t) {
                Ok(done) => done,
                Err(e) => {
                    // Usually an entity that is gone by now.
                    util::failed(format_args!("an effect on {}", t.data.kind.id()), &e);
                    false
                }
            },
            Body::Chain(blocks) => self.run_chain(t, blocks),
            Body::Random(blocks) => {
                blocks.get(util::random_index(blocks.len())).is_some_and(|b| self.run_block(t, b, None))
            }
        };
        t.data = before;
        done
    }

    pub(super) fn mutate(&self, t: &mut Trigger<'_>, mutator: Mutator) -> bool {
        let at = |e: Option<Uuid>| Some(t.ctx.entity(e?).location().ok()?.pos);
        match mutator {
            Mutator::VictimAsPlayer | Mutator::SwapPlayerAndVictim => {
                let Some(victim) = t.data.victim.filter(|v| self.player(*v).is_some()) else {
                    return false;
                };
                if mutator == Mutator::SwapPlayerAndVictim {
                    t.data.victim = Some(t.data.player);
                    t.data.victim_kind = Some(self.keys.player);
                }
                t.data.player = victim;
            }
            Mutator::PlayerAsVictim => {
                t.data.victim = Some(t.data.player);
                t.data.victim_kind = Some(self.keys.player);
            }
            Mutator::LocationToVictim => t.data.location = at(t.data.victim),
            Mutator::LocationToPlayer => t.data.location = at(Some(t.data.player)),
            Mutator::LocationToProjectile => t.data.location = at(t.data.projectile),
            Mutator::LocationToBlock => t.data.location = t.data.block.map(|b| util::center(b.pos)),
        }
        true
    }
}
