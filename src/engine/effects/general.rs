//! Effects that steer other effects: cancelling, chains, temporary holders and auras.

use crate::core::util;
use crate::engine::Engine;
use crate::engine::chains::MAX_DEPTH;
use crate::engine::compile::Built;
use crate::engine::effects::run;
use crate::engine::holder::Active;
use crate::engine::trigger::Slot;

/// Registers this group.
pub fn register(engine: &Engine) {
    engine.register_effect("cancel_event", |_| {
        run(|t| {
            t.out.cancelled = true;
            Ok(true)
        })
    });
    // Runs a chain of `named_chains:` in the main configuration by its id.
    engine.register_effect("run_chain", |args| {
        let id = args.need_text("chain")?;
        run(move |t| {
            let Some(chain) = t.engine.chain(&id).filter(|_| t.depth < MAX_DEPTH) else {
                return Ok(false);
            };
            let level = t.level;
            let engine = std::sync::Arc::clone(t.engine);
            t.depth += 1;
            let any = engine.run_blocks(t, &chain, level);
            t.depth -= 1;
            Ok(any)
        })
    });
    engine.register_effect("replace_value", |args| {
        let value = args.need_num("value")?;
        run(move |t| {
            t.out.amount = value.eval(t);
            Ok(true)
        })
    });
    engine.register_effect("multiply_value", |args| {
        let value = args.need_num("multiplier")?;
        run(move |t| {
            t.out.amount *= value.eval(t);
            Ok(true)
        })
    });
    // Other effects for a while.
    engine.register_effect("add_holder", |args| {
        let duration = args.need_num("duration")?;
        let holder = args.holder()?;
        args.compiler.engine.note_nested(&holder);
        run(move |t| {
            let ticks = u64::try_from(util::round_random(duration.eval(t))).unwrap_or(0).max(1);
            let active = Active { holder: std::sync::Arc::clone(&holder), level: t.level, slot: Slot::None };
            t.engine.give_temporary(t.ctx, t.data.player, active, ticks);
            Ok(true)
        })
    });
    // Other effects for every player around, as long as they are near.
    engine.register_effect("add_permanent_holder_in_radius", |args| {
        let radius = args.need_num("radius")?;
        let holder = args.holder()?;
        args.compiler.engine.note_nested(&holder);
        Some(Built::Aura(radius, holder))
    });
}
