//! Permanent effects: attributes, and numbers the event handlers ask for.

use crate::core::expr::Num;
use crate::engine::Engine;
use crate::engine::attributes::{Attribute, Change};
use crate::engine::compile::Built;
use crate::engine::holder::Passive;

/// Registers this group.
pub fn register(engine: &Engine) {
    for (id, key, kind) in [
        ("hunger_multiplier", "multiplier", Passive::Hunger),
        ("food_multiplier", "multiplier", Passive::Food),
        ("xp_multiplier", "multiplier", Passive::Xp),
        ("regen_multiplier", "multiplier", Passive::Regen),
        ("brew_time_multiplier", "multiplier", Passive::BrewTime),
        ("reel_speed_multiplier", "multiplier", Passive::ReelSpeed),
        ("potion_duration_multiplier", "multiplier", Passive::PotionDuration),
        ("durability_multiplier", "multiplier", Passive::Durability),
        ("elytra_boost_save_chance", "chance", Passive::ElytraBoostSave),
        ("dont_consume_xp_chance", "chance", Passive::DontConsumeXp),
        ("dont_consume_lapis_chance", "chance", Passive::DontConsumeLapis),
        ("rapid_bows", "percent_faster", Passive::RapidBows),
    ] {
        engine.register_effect(id, move |args| Some(Built::Passive(kind, 0, args.need_num(key)?)));
    }
    for (id, kind) in [("feather_step", Passive::FeatherStep), ("keep_item", Passive::KeepItem)] {
        engine.register_effect(id, move |_| Some(Built::Passive(kind, 0, Num::Const(1.0))));
    }
    for (id, key, name, change) in [
        ("movement_speed_multiplier", "multiplier", "movement_speed", Change::Multiply),
        ("attack_speed_multiplier", "multiplier", "attack_speed", Change::Multiply),
        ("dig_speed_multiplier", "multiplier", "block_break_speed", Change::Multiply),
        ("jump_height_multiplier", "multiplier", "jump_strength", Change::Multiply),
        ("gravity_pull_multiplier", "multiplier", "gravity", Change::Multiply),
        ("melee_knockback_multiplier", "multiplier", "attack_knockback", Change::Multiply),
        ("bonus_health", "health", "max_health", Change::Add),
        ("bonus_armor", "armor", "armor", Change::Add),
        ("bonus_luck", "luck", "luck", Change::Add),
        ("knockback_resistance", "resistance", "knockback_resistance", Change::Add),
        ("build_reach", "blocks", "block_interaction_range", Change::Add),
        ("attack_reach", "blocks", "entity_interaction_range", Change::Add),
        ("step_height", "blocks", "step_height", Change::Add),
    ] {
        engine.register_effect(id, move |args| {
            let value = args.need_num(key)?;
            Some(Built::Attribute(Attribute::named(name, change)?, value))
        });
    }
    // Any other attribute by name.
    engine.register_effect("attribute", |args| {
        let name = args.need_text("attribute")?;
        let change = match args.text("operation", "add").as_str() {
            "add" => Change::Add,
            "multiply" => Change::Multiply,
            other => {
                args.note(format_args!("`{other}` is no operation (add, multiply)"));
                return None;
            }
        };
        let value = args.need_num("value")?;
        let Some(attribute) = Attribute::named(&name, change) else {
            args.note(format_args!("`{name}` is no attribute effects can change"));
            return None;
        };
        Some(Built::Attribute(attribute, value))
    });
}
